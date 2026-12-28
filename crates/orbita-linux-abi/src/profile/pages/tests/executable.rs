use super::*;
use crate::memory::PAGE;

fn regions() -> Vec<u8> {
    let p = PAGE as u32;
    let rows = [
        [0, 0, p, p, 5],
        [2 * p, p, 2 * p, 3 * p, 5],
        [5 * p, 3 * p, p - 5, p, 5],
        [6 * p, 4 * p, p, p, 1],
        [7 * p, 5 * p, p, p, 3],
        [8 * p + 32, 6 * p + 32, 2 * p - 32, 2 * p - 32, 5],
        [10 * p, 8 * p, p, p, 5],
    ];
    let plan = 9 * p;
    let n = rows.len() as u32;
    let end = plan + n * 20;
    let mut file = vec![0; end as usize];
    file[..8].copy_from_slice(b"ORBIMG\x03\x01");
    words(&mut file[8..], &[128, p, 64, 1, n, 0, plan, end]);
    for i in 1..9 {
        file[i * p as usize..(i + 1) * p as usize].fill(i as u8);
    }
    for (row, data) in file[plan as usize..].chunks_exact_mut(20).zip(rows) {
        words(row, &data);
    }
    file
}

#[test]
fn every_byte_must_come_from_one_file_backed_executable_region() {
    let mut tar = Vec::new();
    let app = regions();
    add(&mut tar, "app", b'0', "", &app);
    let mut d = scan(&tar).unwrap();
    let p = PAGE;
    let reads = d.window.reads.len();
    for pages in [
        0..0,
        1..p,
        0..p + 1,
        2 * p..p,
        0..BLOCK as u64 + p,
        u64::MAX - p..u64::MAX,
    ] {
        assert_eq!(d.executable_pages("/app", pages), Err("page range"));
    }
    assert!(d.window.plans.is_empty());
    assert!(d.window.spare.is_none());
    assert_eq!(d.window.reads.len(), reads);
    // Hole, BSS, short tail, R, RW, unaligned prefix, different regions, past end.
    for (a, b) in [
        (1, 2),
        (3, 5),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 8),
        (8, 9),
        (9, 11),
        (11, 12),
    ] {
        assert_eq!(
            d.executable_pages("/app", a * p..b * p),
            Err("not executable pages")
        );
    }
    assert!(d.window.spare.is_none());
    for (start, end, src) in [(0, 1, 0), (2, 4, 1), (9, 10, 7), (10, 11, 8)] {
        let pages = start * p..end * p;
        let a = (src * p) as usize;
        let b = a + ((end - start) * p) as usize;
        assert!(*d.executable_pages("/app", pages).unwrap() == app[a..b]);
    }
}

#[test]
fn cached_plans_belong_to_the_resolved_member_in_one_window() {
    let open = |byte| {
        let mut tar = Vec::new();
        let mut file = regions();
        add(&mut tar, "run", b'2', "app", &[]);
        add(&mut tar, "app", b'0', "", &file);
        add(&mut tar, "other", b'0', "", &file);
        file[PAGE as usize] = byte;
        add(&mut tar, "app", b'0', "", &file);
        add(&mut tar, "library", b'0', "", &library());
        let (dir, counts) = with_inventory(&tar).unwrap();
        assert_eq!(counts, (2, 1));
        dir
    };
    let read = |d: &mut Fixture, name| d.executable_pages(name, 2 * PAGE..3 * PAGE).unwrap()[0];
    let (mut a, mut b) = (open(14), open(39));
    assert_eq!(read(&mut a, "/run"), 14);
    assert_eq!(read(&mut a, "/other"), 1);
    assert!(a.executable_pages("/library", 0..PAGE).is_err());
    assert_eq!(read(&mut b, "/app"), 39);
    assert_eq!(read(&mut a, "/app"), 14);
    assert_eq!(a.window.plans.len(), 2);
    assert_eq!(b.window.plans.len(), 2);
}

#[test]
fn both_sides_of_a_seam_stay_verified_until_eviction() {
    let mut tar = Vec::new();
    let mut file = program();
    let b = BLOCK as u64;
    file[BLOCK - SECTOR..2 * BLOCK - SECTOR].fill(0x81);
    file[2 * BLOCK - SECTOR..3 * BLOCK].fill(0x94);
    add(&mut tar, "app", b'0', "", &file);
    let mut d = scan(&tar).unwrap();
    let seam = b - PAGE..b;
    let expected = &file[BLOCK - PAGE as usize..BLOCK];
    assert!(*d.executable_pages("/app", seam.clone()).unwrap() == *expected);
    let before = d.window.reads.len();
    for _ in 0..3 {
        assert_eq!(d.executable_pages("/app", 0..PAGE).unwrap()[0], b'O');
        assert_eq!(d.executable_pages("/app", b..b + PAGE).unwrap()[0], 0x81);
        assert!(*d.executable_pages("/app", seam.clone()).unwrap() == *expected);
    }
    assert_eq!(d.window.reads.len(), before);
    assert_eq!(
        d.executable_pages("/app", 2 * b..2 * b + PAGE).unwrap()[0],
        0x94
    );
    assert_eq!(d.executable_pages("/app", b..b + PAGE).unwrap()[0], 0x81);
    assert_eq!(d.window.reads.len(), before + 1);
    assert!(*d.executable_pages("/app", seam).unwrap() == *expected);
    assert_eq!(d.window.reads.len(), before + 2);
    assert!(*d.executable_pages("/app", b..2 * b).unwrap() == file[BLOCK..2 * BLOCK]);
}

#[test]
fn stale_verified_slots_and_plans_cannot_survive_a_failed_second_read() {
    for short in [false, true] {
        let mut tar = Vec::new();
        add(&mut tar, "app", b'0', "", &program());
        let mut d = scan(&tar).unwrap();
        let first = d.window.first;
        assert_eq!(d.check_program("/app").unwrap().as_deref(), Some("/lib/ld"));
        assert!(d.executable_pages("/app", 0..PAGE).is_ok());
        let reason = if short {
            d.window.disk.get_mut().truncate(first + 2 * BLOCK - 1);
            "body"
        } else {
            // Corrupt an unrequested byte in the second 256 KiB block.
            d.window.disk.get_mut()[first + 2 * BLOCK - 1] ^= 1;
            "digest"
        };
        let b = BLOCK as u64;
        assert_eq!(d.executable_pages("/app", b - PAGE..b), Err(reason));
        let calls = d.window.reads.len();
        assert_eq!(d.executable_pages("/app", 0..PAGE), Err(reason));
        assert_eq!(d.span("/app", 0..1), Err(reason));
        assert_eq!(d.check_program("/app"), Err(reason));
        assert_eq!(d.window.reads.len(), calls);
    }
}

#[test]
fn entry_uses_the_page_containing_the_pc_and_excludes_partial_and_fixed_images() {
    use crate::context::FIXED_BASE;
    use crate::image::command::INTERPRETER;

    let mut tar = Vec::new();
    let mut file = regions();
    let pc = 3 * PAGE as u32 + 9;
    words(&mut file[8..], &[pc]);
    add(&mut tar, "pie", b'0', "", &file);
    words(&mut file[8..], &[5 * PAGE as u32 + 9]);
    add(&mut tar, "partial", b'0', "", &file);

    let base = FIXED_BASE as u32;
    let p = PAGE as u32;
    let mut fixed = vec![0; PAGE as usize + 20];
    fixed[..8].copy_from_slice(b"ORBIMG\x03\x01");
    fixed.extend_from_slice(INTERPRETER.as_bytes());
    let size = fixed.len() as u32;
    words(
        &mut fixed[8..],
        &[
            base + 128,
            p,
            base + 64,
            1,
            1,
            INTERPRETER.len() as u32,
            p,
            size,
            base,
        ],
    );
    words(&mut fixed[p as usize..], &[base, 0, p, p, 5]);
    add(&mut tar, "fixed", b'0', "", &fixed);

    let (mut d, counts) = with_inventory(&tar).unwrap();
    assert_eq!(counts, (3, 0));
    let calls = d.window.reads.len();
    let (entry, page) = d.entry_page("/pie").unwrap();
    assert_eq!(entry, u64::from(pc));
    assert_eq!(page.len(), PAGE as usize);
    assert!(page.iter().all(|&x| x == 2));
    assert_eq!(d.entry_page("/partial"), Err("not executable pages"));
    assert_eq!(d.entry_page("/fixed"), Err("not executable pages"));
    assert_eq!(
        d.executable_pages("/fixed", FIXED_BASE..FIXED_BASE + PAGE),
        Err("not executable pages")
    );
    assert_eq!(d.window.reads.len(), calls);
}

#[test]
fn a_device_error_after_a_full_copy_never_exposes_bytes_or_earlier_entries() {
    struct Device(Vec<u8>, usize);
    impl TelegramSectors for Device {
        fn file_len(&mut self) -> Result<u64> {
            Ok(self.0.len() as u64)
        }
        fn read_sectors(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize> {
            let at = offset as usize;
            let len = dst.len().min(self.0.len() - at);
            dst[..len].copy_from_slice(&self.0[at..at + len]);
            if (at..at + len).contains(&self.1) {
                return Err("device reset");
            }
            Ok(len)
        }
    }
    let mut tar = Vec::new();
    add(&mut tar, "p", b'0', "", &program());
    let (bytes, pin) = pinned(&tar);
    let fail = bytes.len() - tar.len() + BLOCK + SECTOR;
    let win = Window::begin(Device(bytes, fail), &pin).unwrap();
    let (mut d, counts) = TelegramDirectory::scan_inventory(win).unwrap();
    assert_eq!(counts, (1, 0));
    assert_eq!(d.entry_page("/p").unwrap().0, 128);
    let b = BLOCK as u64;
    assert_eq!(d.executable_pages("/p", b - PAGE..b), Err("device reset"));
    let calls = d.window.reads.len();
    assert_eq!(d.entry_page("/p"), Err("device reset"));
    assert_eq!(d.check_program("/p"), Err("device reset"));
    assert_eq!(d.window.reads.len(), calls);
}

#[test]
fn plan_eviction_does_not_change_which_file_is_served() {
    let mut tar = Vec::new();
    let mut file = program();
    let mut names = Vec::new();
    for i in 0..6u8 {
        let name = format!("child{i}");
        file[127] = i;
        add(&mut tar, &name, b'0', "", &file);
        names.push(format!("/{name}"));
    }
    let (mut d, counts) = with_inventory(&tar).unwrap();
    assert_eq!(counts, (6, 0));
    for (i, path) in names.iter().enumerate() {
        let (_, page) = d.entry_page(path).unwrap();
        assert_eq!(page[127], i as u8);
        assert_eq!(d.window.plans.len(), 4);
    }
    for i in [4, 5] {
        assert_eq!(d.entry_page(&names[i]).unwrap().1[127], i as u8);
    }
    let calls = d.window.reads.len();
    for _ in 0..20 {
        for i in [4, 5] {
            let (_, page) = d.entry_page(&names[i]).unwrap();
            assert_eq!(page[127], i as u8);
        }
    }
    assert_eq!(d.window.reads.len(), calls);
}

#[test]
fn two_slots_preserve_the_exact_payload_at_all_sixteen_table_alignments() {
    let mut seen = [false; 16];
    for n in 4..20usize {
        let mut app = program();
        for (i, b) in app[64..3 * BLOCK].iter_mut().enumerate() {
            *b = (i ^ (i / 97) ^ (i / 4099)) as u8;
        }
        // Leave enough opaque bytes after the unchanged mapping plan
        // to vary the number of hashes and thus the first sector split.
        let len = (n - 1) * BLOCK + SECTOR;
        app.resize(len, 0x66);
        words(&mut app[36..], &[len as u32]);
        let mut tar = Vec::new();
        add(&mut tar, "cmd", b'0', "", &app);
        let mut d = scan(&tar).unwrap();
        let skew = d.window.first % SECTOR;
        assert_eq!(skew % 32, 16);
        seen[skew / 32] = true;
        for (a, b) in [
            (0, 64),
            (127, 129),
            (63, 65),
            (128, 192),
            (0, 1),
            (63, 64),
            (124, 188),
            (65, 66),
            (5, 69),
        ] {
            let range = a * PAGE..b * PAGE;
            let expected = &app[range.start as usize..range.end as usize];
            assert!(
                &*d.executable_pages("/cmd", range).unwrap() == expected,
                "skew={skew} pages={a}..{b}"
            );
        }
    }
    assert!(seen.into_iter().all(|x| x));
}

#[test]
#[ignore = "requires ORBITA_TELEGRAM_READY pointing at the exact pinned volume"]
fn original_telegram_entry_pages_need_no_second_plan_read_or_warmup() {
    use crate::profile::COMMAND;
    use std::fs;
    let path = std::env::var_os("ORBITA_TELEGRAM_READY").unwrap();
    let open = || {
        let (d, counts) =
            TelegramDirectory::open_with_inventory(fs::File::open(&path).unwrap()).unwrap();
        assert_eq!(counts, (4, 384));
        d
    };
    let measure = |d: &TelegramDirectory<fs::File>| {
        (
            d.window.reads.len(),
            d.window.verified,
            d.window.sector_bytes(),
        )
    };
    let (mut direct, mut repeated) = (open(), open());
    let baseline = measure(&direct);
    let linker = direct.check_program(COMMAND).unwrap().unwrap();
    assert_eq!(measure(&direct), baseline);
    assert_eq!(measure(&repeated), baseline);
    for name in [COMMAND, linker.as_str()] {
        // Independent control. Resolve the same member and read its checked
        // header and plan anew, then read exactly the same 4096-byte page.
        let f = repeated.index.file(name).unwrap();
        let start = f.start;
        let plan = repeated.window.read_program(f).unwrap();
        let (pc, r) = plan.text_entry().unwrap();
        let want = repeated
            .window
            .span(start + r.start..start + r.end)
            .unwrap();
        let (entry, page) = direct.entry_page(name).unwrap();
        assert_eq!(entry, pc);
        assert!(*page == *want);
    }
    let once = measure(&direct);
    for _ in 0..4 {
        for name in [COMMAND, linker.as_str()] {
            assert_eq!(direct.entry_page(name).unwrap().1.len(), PAGE as usize);
        }
    }
    assert_eq!(measure(&direct), once);
    assert_eq!(once.0, baseline.0 + 2);
    assert!(once.2 < measure(&repeated).2);
    for (label, (reads, checks, bytes)) in [
        ("inventory", baseline),
        ("reread_plans", measure(&repeated)),
        ("reuse_plans", once),
    ] {
        std::println!(
            "entry={label} commands={reads} verified={checks} sector_bytes={bytes} extra={} extra_bytes={}",
            reads - baseline.0,
            bytes - baseline.2
        );
    }
}
