use super::*;
use alloc::{format, vec};
use std::io::Cursor;

#[test]
fn table_and_every_requested_block_are_independently_required() {
    let (file, pin) = super::super::tests::sample();
    let first = file.len() - BLOCK - SECTOR;
    assert!(Window::begin(Cursor::new(&file[..file.len() - 1]), &pin).is_err());
    for at in [0, HEADER, first - 1] {
        let mut bad = file.clone();
        bad[at] ^= 1;
        assert!(Window::begin(Cursor::new(bad), &pin).is_err());
    }
    for at in [first, first + BLOCK - 1, first + BLOCK, file.len() - 1] {
        let mut bad = file.clone();
        bad[at] ^= 1;
        let mut w = Window::begin(Cursor::new(bad), &pin).unwrap();
        assert_eq!(w.span(BLOCK - 1..BLOCK + 1), Err("digest"));
        let requests = w.reads.len();
        assert_eq!(w.span(0..1), Err("digest"));
        assert_eq!(w.span(0..0), Err("digest"));
        assert_eq!(w.reads.len(), requests);
        assert_eq!(w.verified, usize::from(at >= first + BLOCK));
    }
}

#[test]
fn rejected_extents_and_short_reads_cannot_poison_a_cache_hit() {
    let (file, pin) = super::super::tests::sample();
    let mut w = Window::begin(Cursor::new(file), &pin).unwrap();
    for r in [0..BLOCK + 1, usize::MAX..usize::MAX, w.size..w.size + 1] {
        assert_eq!(w.span(r), Err("range"));
    }
    assert!(w.span(0..0).unwrap().is_empty());
    assert_eq!(w.reads.len(), 1);
    assert_eq!(&*w.span(BLOCK..BLOCK + SECTOR).unwrap(), &[37; SECTOR]);
    assert_eq!(w.reads.len(), 2);
    w.disk.get_mut().truncate(w.first + 2 * SECTOR);
    assert_eq!(w.span(0..1), Err("body"));
    assert_eq!(w.span(BLOCK..BLOCK + 1), Err("body"));
    assert_eq!(w.reads.len(), 3);
}

type Fixture = TelegramDirectory<Cursor<Vec<u8>>>;

fn add(tar: &mut Vec<u8>, name: &str, kind: u8, target: &str, file: &[u8]) {
    let mut h = [0; SECTOR];
    h[..name.len()].copy_from_slice(name.as_bytes());
    h[124..135].copy_from_slice(format!("{:011o}", file.len()).as_bytes());
    h[148..156].fill(b' ');
    h[156] = kind;
    h[157..157 + target.len()].copy_from_slice(target.as_bytes());
    let sum = h.iter().map(|&b| u64::from(b)).sum::<u64>();
    h[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
    tar.extend(h);
    tar.extend(file);
    tar.resize(tar.len().next_multiple_of(SECTOR), 0);
}

fn pinned(tar: &[u8]) -> (Vec<u8>, String) {
    let mut volume = b"ORBRDY01".to_vec();
    volume.extend_from_slice(&(tar.len() as u64).to_le_bytes());
    volume.resize(HEADER, 0);
    for block in tar.chunks(BLOCK) {
        volume.extend_from_slice(&Sha256::digest(block));
    }
    let pin = format!("{} {:x}", tar.len(), Sha256::digest(&volume));
    volume.extend_from_slice(tar);
    (volume, pin)
}

fn scan(tar: &[u8]) -> core::result::Result<Fixture, String> {
    let (volume, pin) = pinned(tar);
    TelegramDirectory::scan(Window::begin(Cursor::new(volume), &pin)?)
}

fn words(dst: &mut [u8], values: &[u32]) {
    for (target, word) in dst.chunks_exact_mut(4).zip(values) {
        target.copy_from_slice(&word.to_le_bytes());
    }
}

fn program() -> Vec<u8> {
    let plan = 3 * BLOCK;
    let end = plan + 20 + 7;
    let mut file = vec![0x3e; end];
    file[..64].fill(0);
    file[..8].copy_from_slice(b"ORBIMG\x03\x01");
    words(
        &mut file[8..],
        &[128, 4096, 64, 1, 1, 7, plan as u32, end as u32],
    );
    words(&mut file[plan..], &[0, 0, plan as u32, plan as u32, 5]);
    file[plan + 20..].copy_from_slice(b"/lib/ld");
    file
}

fn library() -> Vec<u8> {
    let mut file = vec![0; 16384];
    file[..8].copy_from_slice(b"ORBIMG\x04\x01");
    words(&mut file[8..], &[0, 16384, 4, 64 + 4 * 28]);
    for (row, words7) in file[64..].chunks_exact_mut(28).zip([
        [1, 1, 0, 0, 512, 512, 4096],
        [1, 5, 4096, 4096, 32, 32, 4096],
        [1, 3, 8192, 8192, 512, 512, 4096],
        [2, 3, 8192, 8192, 32, 32, 8],
    ]) {
        words(row, &words7);
    }
    file
}

#[test]
fn directory_skips_payload_and_never_confuses_the_two_image_kinds() {
    let mut tar = Vec::new();
    add(&mut tar, "app", b'0', "", &program());
    add(&mut tar, "lib/x", b'0', "", &library());
    let mut d = scan(&tar).unwrap();
    // Only the two blocks with archive records. The intermediate payload
    // blocks are neither read nor treated as authenticated.
    assert_eq!((d.window.reads.len(), d.window.verified), (3, 2));
    assert_eq!(d.check_program("/app").unwrap().as_deref(), Some("/lib/ld"));
    assert_eq!(d.check_library("/lib/x"), Ok(()));
    assert!(d.check_program("/lib/x").is_err());
    assert!(d.check_library("/app").is_err());
    let n = d.size("/app").unwrap();
    let before = d.window.reads.len();
    for range in [n..n + 1, usize::MAX..usize::MAX, 0..BLOCK + 1] {
        assert!(d.span("/app", range).is_err());
    }
    assert!(d.span("/app", n..n).unwrap().is_empty());
    assert_eq!(d.window.reads.len(), before);
    assert_eq!(
        d.span("/app", BLOCK..BLOCK + 2).unwrap().as_ref(),
        &[0x3e; 2]
    );
    assert_eq!(d.window.reads.len(), before + 1);
}

#[test]
fn skipped_body_still_requires_authentication_and_failed_reads_are_terminal() {
    let mut tar = Vec::new();
    add(&mut tar, "app", b'0', "", &program());
    add(&mut tar, "end", b'0', "", b"last");
    let (mut file, pin) = pinned(&tar);
    let first = file.len() - tar.len();
    file[first + 2 * BLOCK + 16] ^= 1;
    let mut d = TelegramDirectory::scan(Window::begin(Cursor::new(file), &pin).unwrap()).unwrap();
    assert!(d.check_program("/app").is_ok());
    // The corrupted byte is beyond the returned span but in its second block.
    let start = 2 * BLOCK - SECTOR - 4;
    assert_eq!(d.span("/app", start..start + 8), Err("digest"));
    let calls = d.window.reads.len();
    assert_eq!(d.span("/app", 0..1), Err("digest"));
    assert_eq!(d.span("/end", 0..4), Err("digest"));
    assert_eq!(d.window.reads.len(), calls);
}

#[test]
fn final_sector_padding_is_optional_but_no_file_byte_can_be_missing() {
    let (file, pin) = super::super::tests::sample();
    let mut w = Window::begin(Cursor::new(file), &pin).unwrap();
    w.disk.get_mut().pop();
    assert_eq!(w.span(BLOCK..BLOCK + 1), Err("body"));
}

#[test]
fn record_checks_cover_headers_after_skipped_regions_and_unfinished_records() {
    let mut tar = Vec::new();
    add(&mut tar, "large", b'0', "", &vec![1; 3 * BLOCK]);
    let next = tar.len();
    add(&mut tar, "last", b'0', "", b"x");
    let (mut file, pin) = pinned(&tar);
    let first = file.len() - tar.len();
    file[first + next] ^= 1;
    assert!(TelegramDirectory::scan(Window::begin(Cursor::new(file), &pin).unwrap()).is_err());
    assert!(scan(&tar[..next + SECTOR]).is_err());
    tar[next] ^= 1;
    assert!(scan(&tar).is_err());
    let mut tar = Vec::new();
    add(&mut tar, "app", b'L', "", b"unfinished\0");
    assert!(scan(&tar).is_err());
    let mut tar = Vec::new();
    add(&mut tar, "bin/../file", b'0', "", b"x");
    assert!(scan(&tar).is_err());
}

#[test]
fn aliases_replacements_and_special_entries_follow_the_full_loader() {
    let mut tar = Vec::new();
    add(&mut tar, "bin/ignored", b'0', "", b"discarded");
    add(&mut tar, "bin/ignored", b'2', "../usr/tool", b"");
    add(&mut tar, "name", b'L', "", b"usr/tool\0");
    add(&mut tar, "dummy", b'0', "", b"old");
    add(&mut tar, "path", b'x', "", b"17 path=usr/tool\n");
    add(&mut tar, "dummy", b'0', "", b"new");
    add(&mut tar, "bin/hard", b'1', "usr/tool", b"");
    add(&mut tar, "bin/old", b'2', "ignored", b"");
    add(&mut tar, "bin/old", b'0', "", b"restored");
    add(&mut tar, "loop", b'2', "loop", b"");
    add(&mut tar, "proc/self/file", b'0', "", b"blocked");
    add(&mut tar, ".INSTALL", b'0', "", b"blocked");
    let mut fs = crate::store::Store::new();
    fs.tar(&tar[..]).unwrap();
    let mut d = scan(&tar).unwrap();
    for key in [
        "/bin/ignored",
        "/bin/hard",
        "/bin/old",
        "/usr/tool",
        "/loop",
        "/proc/self/file",
        "/.INSTALL",
        "/dummy",
        "/absent",
    ] {
        let file = fs.file(key);
        assert_eq!(d.size(key).ok(), file.as_ref().ok().map(|f| f.len()));
        if let Ok(file) = file {
            assert_eq!(
                d.span(key, 0..file.len()).unwrap().as_ref(),
                file.as_slice()
            );
        }
    }
    assert_eq!(d.span("/bin/ignored", 0..3).unwrap().as_ref(), b"new");
    assert!(d.size("usr/tool").is_err());
    assert!(d.size("/usr/tool\0").is_err());
}

#[test]
fn forged_sizes_and_writable_code_do_not_pass_via_directory_checks() {
    for (program, pos) in [
        (true, 36),
        (true, 3 * BLOCK + 16),
        (false, 12),
        (false, 64 + 28 + 4),
    ] {
        let mut bytes = if program { self::program() } else { library() };
        bytes[pos] ^= 2;
        let mut tar = Vec::new();
        add(&mut tar, "f", b'0', "", &bytes);
        let mut d = scan(&tar).unwrap();
        if program {
            assert!(d.check_program("/f").is_err());
            assert!(crate::image::Image::parse(&bytes).is_err());
        } else {
            assert!(d.check_library("/f").is_err());
            assert!(crate::image::validate_library(&bytes).is_err());
        }
    }
}

#[test]
#[ignore = "requires ORBITA_TELEGRAM_READY pointing at the exact pinned volume"]
fn every_member_and_alias_matches_the_fully_verified_snapshot() {
    use crate::profile::COMMAND;
    use alloc::sync::Arc;
    use std::fs;

    let path = std::env::var_os("ORBITA_TELEGRAM_READY").unwrap();
    let mut d = TelegramDirectory::open(fs::File::open(&path).unwrap()).unwrap();
    let report = |stage: &str, d: &TelegramDirectory<fs::File>| {
        let mut reads = d.window.reads.clone();
        reads.sort_unstable_by_key(|r| r.start);
        let (mut end, mut unique) = (0, 0);
        for r in reads {
            unique += r.end.saturating_sub(end.max(r.start));
            end = end.max(r.end);
        }
        std::println!(
            "stage={stage} commands={} verified={} sector_bytes={} unique_bytes={unique}",
            d.window.reads.len(),
            d.window.verified,
            d.window.sector_bytes()
        );
    };
    report("index", &d);
    let loader = d.check_program(COMMAND).unwrap().unwrap();
    assert_eq!(d.check_program(&loader), Ok(None));
    assert!(d.window.sector_bytes() < d.window.body_len());
    report("app_loader", &d);

    // Keep the independent full mount out of the directory's counters.
    let bytes = Arc::new(fs::read(path).unwrap());
    let mut volume = Telegram::new(bytes.clone()).unwrap();
    while !volume.check_block().unwrap() {}
    let tree = volume.mount().unwrap();
    let mut files = Vec::new();
    let mut links = 0;
    for (path, contents) in &tree.files {
        if !bytes.as_ptr_range().contains(&contents.as_ptr()) {
            continue; // synthetic runtime files, outside the archive
        }
        let pos = contents.as_ptr() as usize - bytes.as_ptr() as usize - volume.first;
        assert_eq!(d.index.file(path).unwrap(), pos..pos + contents.len());
        assert_eq!(d.size(path), Ok(contents.len()));
        files.push((pos, path.as_str(), contents.as_slice()));
    }
    for path in tree.links.keys() {
        match tree.file(path) {
            Ok(contents) => {
                let pos = contents.as_ptr() as usize - bytes.as_ptr() as usize - volume.first;
                assert_eq!(d.index.file(path).unwrap(), pos..pos + contents.len());
                links += 1;
            }
            Err(_) => assert!(d.size(path).is_err()),
        }
    }
    assert_eq!(d.index.counts(), (files.len(), tree.links.len()));
    files.sort_unstable_by_key(|f| f.0);
    let (mut programs, mut libraries) = (0, 0);
    for &(_, name, bytes) in &files {
        let end = bytes.len().min(8);
        let tag = d.span(name, 0..end).unwrap();
        assert_eq!(&*tag, &bytes[..end]);
        if &*tag == b"ORBIMG\x03\x01" {
            let expected = crate::image::Image::parse(bytes).unwrap().interpreter;
            assert_eq!(d.check_program(name).unwrap(), expected);
            programs += 1;
        } else if &*tag == b"ORBIMG\x04\x01" {
            crate::image::validate_library(bytes).unwrap();
            d.check_library(name).unwrap();
            libraries += 1;
        }
    }
    assert_eq!((programs, libraries), (4, 384));
    report("inventory", &d);

    let mut total = 0;
    for &(pos, name, bytes) in &files {
        let mut off = 0;
        while off < bytes.len() {
            let end = bytes.len().min(off + BLOCK - (pos + off) % BLOCK);
            let chunk = d.span(name, off..end).unwrap();
            assert!(*chunk == bytes[off..end], "contents differ for {name}");
            off = end;
        }
        total += bytes.len();
    }
    assert!(total > 300 << 20);
    report("contents", &d);
    std::println!(
        "files={} links={} resolved_files={links} programs={programs} libraries={libraries} bytes={total}",
        files.len(),
        tree.links.len()
    );
}

#[test]
fn moving_between_disjoint_blocks_keeps_the_untrusted_sector_tail_at_its_real_offset() {
    // Vary the number of hashes to move the body within the last table
    // sector. Blocks contain distinct, non-repeating bytes at each seam.
    for count in [4, 14, 15, 16] {
        let size = (count - 1) * BLOCK + SECTOR;
        let mut bytes = vec![0; size];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = (i ^ (i / 251) ^ (i / BLOCK)) as u8;
        }
        let (file, pin) = pinned(&bytes);
        let mut w = Window::begin(Cursor::new(file), &pin).unwrap();
        for n in [2, 0, count - 2, 1, 2] {
            let start = n * BLOCK;
            let end = start + BLOCK;
            let block = w.span(start..end).unwrap();
            assert!(matches!(block, Cow::Borrowed(_)));
            assert!(*block == bytes[start..end]);
            let saved = w.reads.len();
            assert_eq!(&*w.span(end - 7..end).unwrap(), &bytes[end - 7..end]);
            assert_eq!(w.reads.len(), saved);
            let range = end - 191..end + 511;
            assert_eq!(&*w.span(range.clone()).unwrap(), &bytes[range]);
            assert_eq!(w.reads.len(), saved + 1);
        }
    }
}

#[test]
fn the_sector_interface_rejects_a_short_table_and_invalid_device_counts() {
    struct Device {
        bytes: Vec<u8>,
        bad_offset: u64,
        over: bool,
    }
    impl TelegramSectors for Device {
        fn file_len(&mut self) -> Result<u64> {
            Ok(self.bytes.len() as u64)
        }
        fn read_sectors(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize> {
            let from = offset as usize;
            let count = dst.len().min(self.bytes.len() - from);
            dst[..count].copy_from_slice(&self.bytes[from..from + count]);
            if offset == self.bad_offset {
                return Ok(if self.over { dst.len() + 1 } else { count - 1 });
            }
            dst[count..].fill(0x5a);
            Ok(dst.len())
        }
    }

    let (file, pin) = super::super::tests::sample();
    for over in [true, false] {
        let device = |bad_offset| Device {
            bytes: file.clone(),
            bad_offset,
            over,
        };
        assert!(matches!(Window::begin(device(0), &pin), Err("table")));
        let mut w = Window::begin(device(SECTOR as u64), &pin).unwrap();
        assert_eq!(w.span(0..1), Err("body"));
        assert_eq!(w.span(0..1), Err("body"));
        assert_eq!(w.reads.len(), 2);
    }
    let padded = Device {
        bytes: file,
        bad_offset: u64::MAX,
        over: false,
    };
    let mut w = Window::begin(padded, &pin).unwrap();
    assert_eq!(&*w.span(BLOCK..BLOCK + SECTOR).unwrap(), &[37; SECTOR]);
}

fn with_inventory(tar: &[u8]) -> core::result::Result<(Fixture, (usize, usize)), String> {
    let (file, pin) = pinned(tar);
    TelegramDirectory::scan_inventory(Window::begin(Cursor::new(file), &pin)?)
}

#[test]
fn inventory_reuses_only_the_live_validated_records_without_extra_io() {
    let mut tar = Vec::new();
    let valid = library();
    let mut bad = valid.clone();
    bad[64 + 28 + 4] = 7;
    add(&mut tar, "lib/alias", b'0', "", &bad);
    add(&mut tar, "lib/alias", b'2', "libA", b"");
    add(&mut tar, "lib/libA", b'0', "", b"ORBIMG");
    add(&mut tar, "lib/libA", b'0', "", &valid);
    add(&mut tar, "lib/libB", b'0', "", &valid);
    add(&mut tar, "lib/libC", b'1', "lib/libB", b"");
    add(&mut tar, "empty", b'0', "", b"");
    add(&mut tar, "data", b'0', "", b"just bytes");
    let (mut d, counts) = with_inventory(&tar).unwrap();
    assert_eq!(counts, (0, 2));
    assert_eq!((d.window.reads.len(), d.window.verified), (2, 1));
    assert_eq!(d.check_library("/lib/alias"), Ok(()));
    assert_eq!(d.check_library("/lib/libC"), Ok(()));
    add(&mut tar, "lib/libA", b'0', "", &bad);
    assert!(with_inventory(&tar).is_err());
}

#[test]
fn a_prefix_in_the_neighbouring_sector_cannot_pass_the_inventory_on_its_own() {
    for remaining in [0, SECTOR] {
        let mut tar = Vec::new();
        let len = BLOCK - 2 * SECTOR - remaining;
        add(&mut tar, "first", b'0', "", &vec![0x21; len]);
        add(&mut tar, "lib", b'0', "", &library());
        let (d, counts) = with_inventory(&tar).unwrap();
        assert_eq!(counts, (0, 1));
        assert_eq!(d.window.verified, 2);
        let (mut file, pin) = pinned(&tar);
        let first = file.len() - tar.len();
        file[first + BLOCK + 2000] ^= 1;
        // The final body has no following archive header. Indexing alone
        // does not read it, but inventory must check the entire block.
        let open = || Window::begin(Cursor::new(&file), &pin).unwrap();
        assert_eq!(TelegramDirectory::scan(open()).unwrap().window.verified, 1);
        assert!(matches!(
            TelegramDirectory::scan_inventory(open()),
            Err(e) if e == "digest"
        ));
    }
}

#[test]
fn the_program_plan_must_pass_even_when_a_checked_header_was_resident() {
    let mut tar = Vec::new();
    let mut code = program();
    add(&mut tar, "app", b'0', "", &code);
    assert_eq!(with_inventory(&tar).unwrap().1, (1, 0));
    code[3 * BLOCK + 16] = 7;
    let mut tar = Vec::new();
    add(&mut tar, "app", b'0', "", &code);
    assert!(with_inventory(&tar).is_err());
    for tag in [&b"ORBIMG"[..], b"ORBIMG\x09\x01", b"\x7fELF"] {
        let mut t = Vec::new();
        add(&mut t, "unknown", b'0', "", tag);
        assert!(with_inventory(&t).is_err());
    }
}

#[test]
#[ignore = "requires ORBITA_TELEGRAM_READY pointing at the exact pinned volume"]
fn inventory_from_resident_blocks_matches_a_separate_pass_in_physical_order() {
    use crate::profile::Kind;
    use std::fs;

    let path = std::env::var_os("ORBITA_TELEGRAM_READY").unwrap();
    let file = || fs::File::open(&path).unwrap();
    let (combined, counts) = TelegramDirectory::open_with_inventory(file()).unwrap();
    let mut separate = TelegramDirectory::open(file()).unwrap();
    let mut files: Vec<_> = separate.index.extents().collect();
    files.sort_unstable_by_key(|member| member.start);
    let mut old = (0, 0);
    for f in files {
        let p = f.start
            ..f.end
                .min(f.start + TelegramDirectory::<fs::File>::LIBRARY_PREFIX);
        let bytes = separate.window.span(p).unwrap();
        match TelegramDirectory::<fs::File>::classify(&bytes, &f, &mut Default::default()).unwrap()
        {
            Kind::Program => {
                separate.window.program(f).unwrap();
                old.0 += 1;
            }
            Kind::Library => old.1 += 1,
            Kind::Data => {}
        }
    }
    for (name, dir) in [("separate", &separate), ("combined", &combined)] {
        std::println!(
            "inventory={name} commands={} verified={} sector_bytes={}",
            dir.window.reads.len(),
            dir.window.verified,
            dir.window.sector_bytes()
        );
    }
    assert_eq!(old, (4, 384));
    assert_eq!(counts, old);
    assert_eq!(separate.index.counts(), combined.index.counts());
    assert!(combined.window.sector_bytes() < separate.window.sector_bytes());
}

mod executable;

mod library;
mod retained;
