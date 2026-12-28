use super::*;
use crate::memory::{Memory, PAGE};

fn module(seed: u8) -> Vec<u8> {
    let p = PAGE as u32;
    let b = BLOCK as u32;
    let records = [
        [1, 1, 0, 0, p, p, p],
        [1, 5, p, 3 * p, 3 * b - 2 * p, 3 * b - 2 * p, p],
        [1, 5, 3 * b - p, 3 * b + p, p, p, p],
        [1, 1, 3 * b + 8, 3 * b + 2 * p + 8, 3 * p - 16, 4 * p, p],
        [1, 3, 3 * b + 3 * p, 3 * b + 7 * p, p, p, p],
        [2, 3, 3 * b + 3 * p, 3 * b + 7 * p, 64, 64, 8],
    ];
    let n = records.len() as u32;
    let mut file = vec![0; (3 * b + 4 * p) as usize];
    let end = file.len() as u32;
    file[..8].copy_from_slice(b"ORBIMG\x04\x01");
    words(&mut file[8..], &[0, end, n, 64 + 28 * n]);
    for (target, row) in file[64..].chunks_exact_mut(28).zip(records) {
        words(target, &row);
    }
    for (i, page) in file.chunks_exact_mut(PAGE as usize).enumerate().skip(1) {
        page.fill(seed.wrapping_add(i as u8));
    }
    crate::image::validate_library(&file).unwrap();
    file
}

#[test]
fn immutable_loads_require_exact_rights_and_unrounded_virtual_boundaries() {
    let p = PAGE;
    let b = BLOCK as u64;
    let f = module(19);
    let mut tar = Vec::new();
    add(&mut tar, "lib", b'0', "", &f);
    let (mut d, counts) = with_inventory(&tar).unwrap();
    assert_eq!(counts, (0, 1));
    let start = d.window.reads.len();
    for pages in [
        p..p,
        1..p,
        0..p + 1,
        3 * p..p,
        0..b + p,
        u64::MAX - p..u64::MAX,
    ] {
        assert_eq!(d.library_pages("/lib", pages, 5), Err("page range"));
    }
    for rights in [0, 2, 3, 4, 6, 7, u32::MAX] {
        assert_eq!(
            d.library_pages("/lib", 3 * p..4 * p, rights),
            Err("library rights")
        );
    }
    assert_eq!(d.window.reads.len(), start);
    // Wrong permission, gap, two neighbouring RX loads, a partial page
    // at either end, BSS and a writable load, even on read-only access.
    for (at, n, prot) in [
        (0, p, 5),
        (3 * p, p, 1),
        (p, p, 1),
        (3 * b, 2 * p, 5),
        (3 * b + 2 * p, p, 1),
        (3 * b + 4 * p, p, 1),
        (3 * b + 5 * p, p, 1),
        (3 * b + 7 * p, p, 1),
        (3 * b + 7 * p, p, 5),
        (1 << 40, p, 5),
    ] {
        assert_eq!(
            d.library_pages("/lib", at..at + n, prot),
            Err("not immutable library pages")
        );
    }
    assert_eq!(d.window.reads.len(), start);
    for (at, n, prot, source) in [
        (0, p, 1, 0),
        (3 * p, b, 5, p),
        (3 * b + p, p, 5, 3 * b - p),
        (3 * b + 3 * p, p, 1, 3 * b + p),
    ] {
        let actual = d.library_pages("/lib", at..at + n, prot).unwrap();
        assert_eq!(actual.as_ref(), &f[source as usize..(source + n) as usize]);
    }
}

#[test]
fn only_final_aliases_to_a_valid_library_in_the_same_window_are_eligible() {
    let p = PAGE;
    let open = |seed| {
        let mut tar = Vec::new();
        add(&mut tar, "run", b'2', "lib", &[]);
        add(&mut tar, "lib", b'0', "", &module(2));
        add(&mut tar, "lib", b'0', "", &module(seed));
        add(&mut tar, "program", b'0', "", &program());
        add(&mut tar, "replaced", b'0', "", &module(19));
        add(&mut tar, "replaced", b'0', "", b"data");
        let (dir, counts) = with_inventory(&tar).unwrap();
        assert_eq!(counts, (1, 1));
        dir
    };
    let (mut a, mut b) = (open(21), open(37));
    let read = |d: &mut Fixture, name: &str| d.library_pages(name, 3 * p..4 * p, 5).unwrap()[0];
    assert_eq!(read(&mut a, "/run"), 22);
    assert_eq!(read(&mut b, "/run"), 38);
    assert_eq!(read(&mut a, "/lib"), 22);
    for name in ["/program", "/replaced", "/missing"] {
        assert!(a.library_pages(name, 3 * p..4 * p, 5).is_err());
    }
    // A malformed auxiliary record invalidates earlier, well-formed loads.
    let mut bad = module(10);
    words(&mut bad[64 + 5 * 28 + 16..], &[15, 15]);
    let mut tar = Vec::new();
    add(&mut tar, "bad", b'0', "", &bad);
    assert!(with_inventory(&tar).is_err());
    assert!(
        scan(&tar)
            .unwrap()
            .library_pages("/bad", 3 * p..4 * p, 5)
            .is_err()
    );
}

#[test]
fn the_second_block_must_pass_before_any_page_or_mapping_is_available() {
    let b = BLOCK as u64;
    let p = PAGE;
    let mut tar = Vec::new();
    add(&mut tar, "mod", b'0', "", &module(54));
    for shortened in [false, true] {
        let (mut d, _) = with_inventory(&tar).unwrap();
        let mut vm = Memory::default();
        let base = vm.allocate(p, p, 0).unwrap();
        assert_eq!(d.library_pages("/mod", 3 * p..4 * p, 5).unwrap()[0], 55);
        let at = d.window.first + 2 * BLOCK + 2 * SECTOR;
        let volume = d.window.disk.get_mut();
        if shortened {
            volume.truncate(at)
        } else {
            volume[at] ^= 1
        }
        // The requested page ends after the first 512 bytes of block 2.
        // Damage further on still invalidates the whole page.
        let error = d
            .library_pages("/mod", 2 * b + p..2 * b + 2 * p, 5)
            .map(|data| vm.commit_image(base, p, 5, &data).unwrap())
            .unwrap_err();
        assert_eq!(error, if shortened { "body" } else { "digest" });
        assert!(vm.read(base, 1).is_err() && !vm.executable_at(base));
        let before = d.window.reads.len();
        assert_eq!(d.library_pages("/mod", 3 * p..4 * p, 5), Err(error));
        assert_eq!(d.span("/mod", 0..1), Err(error));
        assert_eq!(d.window.reads.len(), before);
    }
}

#[test]
fn bounded_metadata_can_fall_back_to_rechecking_a_member() {
    let p = PAGE;
    let mut tar = Vec::new();
    add(&mut tar, "lib", b'0', "", &module(19));
    let mut d = scan(&tar).unwrap();
    // The direct directory has no inventory. Exhaust the optional index
    // using other extents, so the final plan must be recovered from disk.
    let mut plans = super::super::library::Libraries::inventory();
    for i in 0..1100 {
        plans.remember(1_000_000 + i * BLOCK, 0, 0, PAGE as u32, 1, true);
    }
    plans.finish();
    d.libraries = plans;
    assert_eq!(d.library_pages("/lib", 3 * p..4 * p, 5).unwrap()[0], 20);
    assert_eq!(d.library_file_pages("/lib", p..2 * p, 5).unwrap()[0], 20);
    assert!(d.library_pages("/lib", 3 * p..4 * p, 1).is_err());
}

#[test]
fn mapping_offsets_are_relative_to_the_file_and_cannot_authorize_aliased_loads() {
    let p = PAGE;
    let b = BLOCK as u64;
    let original = module(7);
    let mut tar = Vec::new();
    add(&mut tar, "lib", b'0', "", &original);
    add(&mut tar, "alias", b'2', "lib", &[]);
    for mut d in [scan(&tar).unwrap(), with_inventory(&tar).unwrap().0] {
        let page = d.library_file_pages("/alias", p..2 * p, 5).unwrap();
        assert_eq!(page.as_ref(), &original[p as usize..2 * p as usize]);
        assert_eq!(d.library_pages("/lib", 3 * p..4 * p, 5).unwrap()[0], 8);
        assert_eq!(
            d.library_file_pages("/lib", 3 * p..4 * p, 5).unwrap()[0],
            10
        );
        for (at, n, prot) in [
            (p, p, 1),
            (0, p, 5),
            (3 * b - 2 * p, 2 * p, 5),
            (3 * b, p, 1),
            (3 * b + 3 * p, p, 1),
            (1 << 41, p, 5),
        ] {
            assert_eq!(
                d.library_file_pages("/lib", at..at + n, prot),
                Err("not immutable library pages")
            );
        }
        assert!(d.library_file_pages("/lib", p..p + 1, 5).is_err());
        assert!(d.library_file_pages("/lib", p..2 * p, 3).is_err());
    }

    // A tiny writable LOAD and its DYNAMIC record point into the RX
    // payload. The image is well formed, but file offsets alone cannot
    // distinguish the aliases. Neither named range can use this shortcut.
    let mut f = original;
    for index in [4, 5] {
        words(&mut f[64 + index * 28 + 8..], &[p as u32]);
        words(&mut f[64 + index * 28 + 16..], &[64, 64]);
    }
    crate::image::validate_library(&f).unwrap();
    let mut tar = Vec::new();
    add(&mut tar, "lib", b'0', "", &f);
    for mut d in [scan(&tar).unwrap(), with_inventory(&tar).unwrap().0] {
        assert!(d.library_file_pages("/lib", p..2 * p, 5).is_err());
        assert!(d.library_file_pages("/lib", 2 * p..3 * p, 5).is_err());
        assert_eq!(d.library_pages("/lib", 3 * p..4 * p, 5).unwrap()[0], 8);
        assert_eq!(d.library_file_pages("/lib", 0..p, 1).unwrap()[0], b'O');
    }
}

#[test]
#[ignore = "requires ORBITA_TELEGRAM_READY pointing at the exact pinned volume"]
fn all_immutable_library_pages_match_verified_files_and_final_permissions() {
    use alloc::sync::Arc;
    use std::fs;
    let path = std::env::var_os("ORBITA_TELEGRAM_READY").unwrap();
    let open = || {
        let (dir, counts) =
            TelegramDirectory::open_with_inventory(fs::File::open(&path).unwrap()).unwrap();
        assert_eq!(counts, (4, 384));
        dir
    };
    let (mut direct, mut repeated, mut offsets) = (open(), open(), open());
    repeated.libraries = Default::default();
    let measure = |d: &TelegramDirectory<fs::File>| (d.window.reads.len(), d.window.sector_bytes());
    let start = measure(&direct);
    assert_eq!(measure(&repeated), start);
    let (mut retained, counts) =
        TelegramDirectory::open_for_pages(fs::File::open(&path).unwrap(), 256).unwrap();
    assert_eq!(counts, (4, 384));
    let with_retention = measure(&retained);
    assert!(with_retention.0 <= start.0 && with_retention.1 <= start.1);
    // An independently verified full mount is the byte oracle.
    let mut volume = Telegram::new(Arc::new(fs::read(&path).unwrap())).unwrap();
    while !volume.check_block().unwrap() {}
    let store = volume.mount().unwrap();
    let (mut libs, mut regions, mut pages, mut executable, mut seams) = (0, 0, 0, 0, 0);
    for (path, content) in &store.files {
        let f = content.as_slice();
        if !f.starts_with(b"ORBIMG\x04\x01") {
            continue;
        }
        libs += 1;
        crate::image::validate_library(f).unwrap();
        let member = direct.index.file(path).unwrap();
        let count = u32::from_le_bytes(f[16..20].try_into().unwrap()) as usize;
        for load in f[64..].chunks_exact(28).take(count) {
            let word = |i: usize| u32::from_le_bytes(load[i..i + 4].try_into().unwrap());
            let rights = word(4);
            if word(0) != 1 || !matches!(rights, 1 | 5) {
                continue;
            }
            let address = u64::from(word(12));
            let begin = address.next_multiple_of(PAGE);
            let end = (address + u64::from(word(16))) / PAGE * PAGE;
            if begin >= end {
                continue;
            }
            regions += 1;
            let mut vm = Memory::default();
            let base = vm.allocate(end - begin, PAGE, 0).unwrap();
            for at in (begin..end).step_by(PAGE as usize) {
                let src = word(8) as usize + (at - address) as usize;
                let want = &f[src..src + PAGE as usize];
                let range = at..at + PAGE;
                let page = direct.library_pages(path, range.clone(), rights).unwrap();
                assert_eq!(page.as_ref(), want);
                assert_eq!(
                    retained
                        .library_pages(path, range.clone(), rights)
                        .unwrap()
                        .as_ref(),
                    want
                );
                assert_eq!(
                    repeated
                        .library_pages(path, range, rights)
                        .unwrap()
                        .as_ref(),
                    want
                );
                let by_offset = src as u64..src as u64 + PAGE;
                let from_file = offsets.library_file_pages(path, by_offset, rights).unwrap();
                assert_eq!(from_file.as_ref(), want);
                let dst = base + (at - begin);
                vm.commit_image(dst, PAGE, rights, &from_file).unwrap();
                assert_eq!(vm.read(dst, PAGE as usize).unwrap(), want);
                assert_eq!(vm.executable_at(dst), rights == 5);
                assert!(vm.writable(dst, 1).is_err());
                pages += 1;
                executable += usize::from(rights == 5);
                seams += usize::from((member.start + src) % BLOCK + PAGE as usize > BLOCK);
            }
        }
    }
    assert_eq!(
        (libs, regions, pages, executable, seams),
        (384, 544, 9718, 5055, 152)
    );
    std::println!(
        "libraries={libs} regions={regions} pages={pages} executable={executable} seams={seams} inventory={start:?} cached={:?} rechecked={:?}",
        measure(&direct),
        measure(&repeated)
    );
    std::println!(
        "retained_inventory={with_retention:?} retained={:?}",
        measure(&retained)
    );
    assert_eq!(offsets.window.reads, direct.window.reads);
    std::println!("file_offsets={:?}", measure(&offsets));
    assert!(measure(&retained).0 < measure(&direct).0);
    assert!(measure(&retained).1 < measure(&direct).1);
    assert!(measure(&direct).0 < measure(&repeated).0);
    assert!(measure(&direct).1 < measure(&repeated).1);
}
