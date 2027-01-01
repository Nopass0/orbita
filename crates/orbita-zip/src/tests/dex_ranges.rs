use super::*;
use alloc::vec;
const XML: &str = "AndroidManifest.xml";

fn fixture(names: &[&str]) -> Vec<u8> {
    let mut f = Fixture::default();
    f.push(XML, &stored(b"manifest"));
    for name in names {
        f.push(name, &stored(name.as_bytes()));
    }
    f.finish()
}

fn reader(bytes: &[u8]) -> impl FnMut(usize, &mut [u8]) -> Option<usize> + '_ {
    |at, out| {
        assert!(out.len() <= 65536);
        out.copy_from_slice(&bytes[at..at + out.len()]);
        Some(out.len())
    }
}

#[test]
fn mixed_dex_chunks_and_crc_skip_unrelated_payloads() {
    let mut f = Fixture::default();
    let skip = "assets/unused";
    let start = 30 + skip.len();
    f.push(skip, &stored(&vec![17; 1 << 20]));
    let end = f.body.len();
    let mut data = vec![0u8; 153719];
    let mut state = 41u32;
    for x in &mut data {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        *x = (state >> 24) as u8;
    }
    let packed = miniz_oxide::deflate::compress_to_vec(&data, 3);
    assert!(packed.len() > 2 * 65536);
    f.push(
        "classes2.dex",
        &Entry {
            packed: &packed,
            deflated: true,
            ..stored(&data)
        },
    );
    f.push(XML, &stored(b"manifest"));
    f.push("classes.dex", &stored(b"primary"));
    let bytes = f.finish();
    let (raw, mut zip) = AndroidDex::open(bytes.len(), |at, out| {
        assert!(at + out.len() <= start || at >= end);
        reader(&bytes)(at, out)
    })
    .unwrap();
    assert_eq!(raw, b"manifest");
    assert_eq!(zip.files(), 2);
    assert_eq!(zip.take(0), Err(Bad));
    assert_eq!(zip.take(3), Err(Bad));
    assert_eq!(zip.take(2).unwrap(), data);
    assert_eq!(zip.take(2), Err(Bad));
    assert_eq!(zip.take(1).unwrap(), b"primary");
}

#[test]
fn dex_names_must_be_canonical_and_contiguous() {
    for names in [
        &[][..],
        &["classes2.dex"],
        &["classes.dex", "classes3.dex"],
        &["classes.dex", "classes1.dex"],
        &["classes.dex", "classes02.dex"],
        &["classes.dex", "classes.dex"],
        &["classes.dex", "classes5.dex"],
    ] {
        let b = fixture(names);
        assert!(AndroidDex::open(b.len(), reader(&b)).is_err());
    }
    let b = fixture(&[
        "classes3.dex",
        "classes.dex",
        "classes4.dex",
        "classes2.dex",
    ]);
    let (_, mut zip) = AndroidDex::open(b.len(), reader(&b)).unwrap();
    assert_eq!(zip.files(), 4);
    assert_eq!(zip.take(4).unwrap(), b"classes4.dex");
}

#[test]
fn wrong_size_short_reads_extra_deflate_and_bad_crc_do_not_return_a_member() {
    for suffix in [0, 1, 2, 3, 4] {
        let data = b"a compressed member";
        let mut packed = miniz_oxide::deflate::compress_to_vec(data, 4);
        if suffix == 0 {
            packed.push(0);
        }
        if suffix == 1 {
            packed.pop();
        }
        let mut item = Entry {
            packed: &packed,
            deflated: true,
            ..stored(data)
        };
        match suffix {
            2 => item.size += 1,
            3 => item.size -= 1,
            4 => item.crc ^= 1,
            _ => {}
        }
        let mut f = Fixture::default();
        f.push(XML, &stored(b"manifest"));
        f.push("classes.dex", &item);
        let b = f.finish();
        let (_, mut zip) = AndroidDex::open(b.len(), reader(&b)).unwrap();
        assert_eq!(zip.take(1), Err(Error::Integrity));
        assert_eq!(zip.take(1), Err(Bad));
    }
    let b = fixture(&["classes.dex"]);
    let (_, mut zip) = AndroidDex::open(b.len(), |at, out| {
        if out.len() == "classes.dex".len() {
            return Some(out.len() - 1);
        }
        reader(&b)(at, out)
    })
    .unwrap();
    assert_eq!(zip.take(1), Err(Bad));
}

#[test]
fn size_budgets_precede_large_allocations_and_payload_io() {
    assert!(matches!(
        AndroidDex::open(MAX_INDEX + 1, |_, _| unreachable!()),
        Err(Error::Limit)
    ));
    for sizes in [[(16 << 20) + 1, 0], [16 << 20, (8 << 20) + 1]] {
        let mut f = Fixture::default();
        f.push(XML, &stored(b"manifest"));
        for (name, size) in ["classes.dex", "classes2.dex"].into_iter().zip(sizes) {
            f.push(
                name,
                &Entry {
                    packed: b"s",
                    size,
                    deflated: true,
                    crc: 0,
                },
            );
        }
        let b = f.finish();
        assert!(matches!(
            AndroidDex::open(b.len(), |at, out| {
                assert!(out.len() > 10);
                reader(&b)(at, out)
            }),
            Err(Error::Limit)
        ));
    }
}

#[test]
fn primary_reads_only_the_manifest_and_one_dex_with_the_larger_directory() {
    let mut f = Fixture::default();
    f.push(XML, &stored(b"manifest"));
    f.push("classes.dex", &stored(b"main"));
    let mut excluded = Vec::new();
    for name in [
        "classes2.dex",
        "classes3.dex",
        "classes4.dex",
        "classes5.dex",
        "classes6.dex",
        "lib/x86_64/native.so",
    ] {
        let start = f.body.len() + 30 + name.len();
        f.push(name, &stored(&[23; 777]));
        excluded.push(start..start + 777);
    }
    let b = f.finish();
    assert!(AndroidDex::open(b.len(), reader(&b)).is_err());
    let report = AndroidPrimary::read_at(b.len(), |at, out| {
        assert!(
            excluded
                .iter()
                .all(|r| at >= r.end || at + out.len() <= r.start)
        );
        reader(&b)(at, out)
    })
    .unwrap();
    assert_eq!(report.files, 6);
    assert_eq!(report.manifest, b"manifest");
    assert_eq!(report.dex, b"main");
    assert!(report.layout.records_end <= report.layout.central);
    assert!(report.layout.central < report.layout.eocd);
    assert!(matches!(
        AndroidPrimary::read_at(MAX_MANIFEST_REPORT + 1, |_, _| unreachable!()),
        Err(Error::Limit)
    ));
    assert!(AndroidPrimary::read_at(b.len(), |_, out| out.len().checked_sub(1)).is_err());
}

#[test]
fn primary_never_ignores_unknown_numeric_slots_or_bad_crc() {
    for bad in [
        "classes1.dex",
        "classes00.dex",
        "classes005.dex",
        "classes33.dex",
        "classes18446744073709551617.dex",
        "classes6.dex",
    ] {
        let b = fixture(&["classes.dex", bad]);
        assert!(AndroidPrimary::read_at(b.len(), reader(&b)).is_err());
    }
    let mut b = fixture(&["classes.dex"]);
    let start = 30 + XML.len() + "manifest".len() + 30 + "classes.dex".len();
    b[start] ^= 1;
    assert!(matches!(
        AndroidPrimary::read_at(b.len(), reader(&b)),
        Err(Error::Integrity)
    ));
}

#[test]
fn module_scan_borrows_one_member_at_a_time_and_keeps_one_selection_per_slot() {
    let names = [
        "classes.dex",
        "classes2.dex",
        "classes3.dex",
        "classes4.dex",
        "classes5.dex",
    ];
    let b = fixture(&names);
    assert!(AndroidDex::open(b.len(), reader(&b)).is_err());
    let (manifest, scan, layout) = AndroidModules::open(b.len(), reader(&b)).unwrap();
    assert_eq!(manifest, b"manifest");
    assert!(layout.records_end <= layout.central);
    let mut count = 0;
    let mut selected = scan
        .scan(|number, body, capacity| {
            count += 1;
            assert_eq!(number, count);
            assert_eq!(body, names[number - 1].as_bytes());
            assert_eq!(capacity, body.len());
            Ok::<_, Error>(())
        })
        .unwrap();
    assert_eq!(count, names.len());
    assert_eq!(selected.files(), count);
    assert_eq!(selected.take(5).unwrap(), names[4].as_bytes());
    assert!(selected.take(5).is_err());
    assert_eq!(selected.take(3).unwrap(), names[2].as_bytes());

    let (_, scan, _) = AndroidModules::open(b.len(), reader(&b)).unwrap();
    let mut end = 0;
    let result = scan.scan(|number, _, _| {
        end = number;
        if number == 2 {
            Err(Error::Limit)
        } else {
            Ok(())
        }
    });
    assert!(matches!(result, Err(Error::Limit)));
    assert_eq!(end, 2);
}

#[test]
fn module_scan_rejects_missing_ranges_bad_secondary_crc_and_oversize_before_publication() {
    assert!(matches!(
        AndroidModules::open(MAX_MANIFEST_REPORT + 1, |_, _| unreachable!()),
        Err(Error::Limit)
    ));
    let mut b = fixture(&["classes.dex", "classes2.dex"]);
    assert!(AndroidModules::open(b.len(), |_, out| out.len().checked_sub(1)).is_err());
    let start = 30
        + XML.len()
        + "manifest".len()
        + 30
        + 2 * "classes.dex".len()
        + 30
        + "classes2.dex".len();
    b[start] ^= 1;
    let (_, scan, _) = AndroidModules::open(b.len(), reader(&b)).unwrap();
    let mut count = 0;
    let result = scan.scan(|_, _, _| {
        count += 1;
        Ok::<_, Error>(())
    });
    assert!(matches!(result, Err(Error::Integrity)));
    assert_eq!(count, 1);
}

#[test]
fn compressed_members_align_full_input_pages_without_reading_padding() {
    const PAGE: usize = 1 << 16;
    let dex = "classes.dex";
    let padding = "assets/padding";
    let mut seed = 41u32;
    let body: Vec<u8> = (0..3 * PAGE + 87)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 25) as u8
        })
        .collect();
    // Exercise short prefixes with both stored and dynamic block headers.
    for level in [0, 4] {
        let packed = miniz_oxide::deflate::compress_to_vec(&body, level);
        assert_eq!((packed[0] >> 1) & 3, if level == 0 { 0 } else { 2 });
        assert!(packed.len() > 2 * PAGE);
        for prefix in [1, 2, 3, 7, 4096, PAGE - 1, PAGE] {
            let mut f = Fixture::default();
            f.push(XML, &stored(b"manifest"));
            let start = 2 * PAGE - prefix;
            let pad = start - f.body.len() - 60 - padding.len() - dex.len();
            f.push(padding, &stored(&vec![0; pad]));
            f.push(
                dex,
                &Entry {
                    packed: &packed,
                    deflated: true,
                    ..stored(&body)
                },
            );
            assert_eq!(f.body.len(), start + packed.len());
            let bytes = f.finish();
            let mut seen = Vec::new();
            let (_, mut zip) = AndroidDex::open(bytes.len(), |at, out| {
                if (start..start + packed.len()).contains(&at) {
                    seen.push((at, out.len()));
                }
                reader(&bytes)(at, out)
            })
            .unwrap();
            assert_eq!(zip.take(1).unwrap(), body);
            drop(zip);
            assert_eq!(seen[0], (start, prefix));
            assert_eq!(seen[1], (2 * PAGE, PAGE));
            assert_eq!(seen.iter().map(|r| r.1).sum::<usize>(), packed.len());
            assert!(seen.windows(2).all(|r| r[0].0 + r[0].1 == r[1].0));
            let (_, mut short) = AndroidDex::open(bytes.len(), |at, out| {
                if at == 2 * PAGE && out.len() == PAGE {
                    return Some(PAGE - 1);
                }
                reader(&bytes)(at, out)
            })
            .unwrap();
            assert!(short.take(1).is_err());
        }
    }
}

#[test]
fn stored_dex_pages_fill_the_final_member_at_exact_offsets() {
    const PAGE: usize = 65536;
    for case in 0..3 {
        let mut f = Fixture::default();
        f.push(XML, &stored(b"manifest"));
        let dex = "classes.dex";
        let start = f.body.len() + 30 + dex.len();
        let len = [2 * PAGE - start - 1, 2 * PAGE - start, 3 * PAGE + 79][case];
        let data = vec![0x4c; len];
        f.push(dex, &stored(&data));
        let mut source = f.finish();
        let mut targets = Vec::new();
        let (_, mut archive) = AndroidDex::open(source.len(), |at, out| {
            if (start..start + len).contains(&at) {
                targets.push((at, out.len(), out.as_ptr()));
            }
            reader(&source)(at, out)
        })
        .unwrap();
        let bytes = archive.take(1).unwrap();
        drop(archive);
        assert_eq!(bytes, data);
        assert_eq!(targets.len(), [2, 2, 4][case]);
        assert_eq!(targets[0].1, if case == 0 { PAGE } else { PAGE - start });
        for (at, n, ptr) in targets {
            assert_eq!(ptr, bytes[at - start..].as_ptr());
            let max = if case == 0 { PAGE } else { PAGE - at % PAGE };
            assert_eq!(n, max.min(start + len - at));
        }
        source[PAGE + 17] ^= 1;
        let (_, mut changed) = AndroidDex::open(source.len(), reader(&source)).unwrap();
        assert_eq!(changed.take(1), Err(Error::Integrity));
    }
}

#[test]
fn application_scan_moves_primary_and_uses_one_private_secondary_buffer() {
    let files = [
        ("classes.dex", vec![8; 321]),
        ("classes2.dex", vec![2; 8097]),
        ("classes3.dex", vec![3; 113]),
        ("classes4.dex", vec![4; 65538]),
        ("classes5.dex", vec![5; 65537]),
    ];
    let mut f = Fixture::default();
    f.push(XML, &stored(b"manifest"));
    for (name, data) in &files[..4] {
        let packed = miniz_oxide::deflate::compress_to_vec(data, 4);
        f.push(
            name,
            &Entry {
                packed: &packed,
                deflated: true,
                ..stored(data)
            },
        );
    }
    let (name, data) = &files[4];
    let at = f.body.len() + 30 + name.len();
    f.push(name, &stored(data));
    let bytes = f.finish();
    let mut observed = 0;
    let (_, scan, _) = AndroidModules::open(bytes.len(), |offset, out| {
        if (at..at + data.len()).contains(&offset) {
            // Even a caller that can inspect the destination before
            // writing a stored entry must not see a previous DEX.
            assert!(out.iter().all(|&byte| byte == 0));
            observed += out.len();
        }
        reader(&bytes)(offset, out)
    })
    .unwrap();
    let mut views = Vec::new();
    let mut source = None;
    let primary = scan
        .scan_application_with_primary(|file, body, capacity, primary| {
            let address = *source.get_or_insert(body.as_ptr());
            assert_eq!(primary.as_ptr(), address);
            assert_eq!(primary, files[0].1);
            assert_eq!(file, views.len() + 1);
            assert_eq!(body, files[file - 1].1);
            views.push((body.as_ptr(), capacity));
            Ok::<_, Error>(())
        })
        .unwrap();
    assert_eq!(observed, data.len());
    assert_eq!(views.len(), files.len());
    assert_eq!(views[0], (primary.as_ptr(), primary.capacity()));
    assert_eq!(primary, files[0].1);
    assert_ne!(views[0].0, views[1].0);
    assert!(views[1].1 >= files[3].1.len());
    assert!(views[1..].iter().all(|view| *view == views[1]));
}

#[test]
fn application_scan_never_fills_a_truncated_stream_with_an_older_member() {
    let first = vec![7; 4096];
    let short = &first[..19];
    for fail in 0..4 {
        let mut f = Fixture::default();
        f.push(XML, &stored(b"manifest"));
        f.push("classes.dex", &stored(b"primary"));
        f.push("classes2.dex", &stored(&first));
        let mut packed = miniz_oxide::deflate::compress_to_vec(short, 4);
        if fail == 1 {
            packed.push(0);
        }
        let mut entry = Entry {
            packed: &packed,
            deflated: true,
            // A stale tail would even match this member's declared CRC.
            ..stored(if fail == 0 { &first } else { short })
        };
        if fail == 2 {
            entry.crc ^= 1;
        }
        f.push("classes3.dex", &entry);
        let bytes = f.finish();
        let (_, scan, _) = AndroidModules::open(bytes.len(), reader(&bytes)).unwrap();
        let mut last = 0;
        let result = scan.scan_application(|file, _, _| {
            last = file;
            if fail == 3 && file == 2 {
                return Err(Error::Limit);
            }
            Ok(())
        });
        assert_eq!(last, 2);
        assert_eq!(
            result,
            Err(if fail == 3 {
                Error::Limit
            } else {
                Error::Integrity
            })
        );
    }
}
