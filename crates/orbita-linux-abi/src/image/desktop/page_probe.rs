//! Only the host can model faults. No user instruction is entered here.
//! There is no path to a Store from an incomplete volume.
use super::{HEADER, Image, PAGE, down, read_directory};
use crate::memory::Memory;
use crate::profile::{COMMAND, Telegram, pages::Window};
use alloc::{format, sync::Arc, vec, vec::Vec};
use core::ops::Range;
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read, Seek};

const READ: u32 = 1;
const WRITE: u32 = 2;
const EXEC: u32 = 4;
type Result<T> = core::result::Result<T, &'static str>;

struct Probe<R> {
    disk: Window<R>,
    member: usize,
    image: Image,
    vm: Memory,
    base: u64,
}

impl<R: Read + Seek> Probe<R> {
    // Model a private, stopped root with one image and no MAP_FIXED,
    // mprotect, forks or concurrent requests. All offsets below are
    // relative to the pinned body, never arbitrary device addresses.
    fn open(mut disk: Window<R>, extent: Range<usize>) -> Result<Self> {
        let member = extent.start;
        let image = disk.read_program(extent)?;
        if image.fixed.is_some() {
            return Err("fixed");
        }
        let mut vm = Memory::default();
        let base = vm
            .allocate(image.end, image.alignment, 0)
            .map_err(|_| "reservation")?;
        Ok(Self {
            disk,
            member,
            image,
            vm,
            base,
        })
    }

    // Only the prefix of a partial first page may precede its segment.
    // Exclude all bytes beyond the last source byte, even a region plan.
    fn source(&self, page: u64) -> (u32, Range<usize>) {
        let i = self
            .image
            .segments
            .partition_point(|s| s.address + s.memory <= page);
        let Some(s) = self
            .image
            .segments
            .get(i)
            .filter(|s| down(s.address) <= page)
        else {
            return (READ | WRITE, self.member..self.member);
        };
        let end = self.member + s.offset + s.file;
        let start = self.member + s.offset - (s.address % PAGE) as usize;
        let from = end.min(start + (page - down(s.address)) as usize);
        (s.protection(), from..end.min(from + PAGE as usize))
    }

    fn missing(&mut self, address: u64, access: u32) -> Result<()> {
        let offset = address
            .checked_sub(self.base)
            .filter(|&n| n < self.image.end)
            .ok_or("address")?;
        let page = down(offset);
        let (prot, range) = self.source(page);
        if !matches!(access, READ | WRITE | EXEC) || prot & access == 0 {
            return Err("permission");
        }
        if self.vm.readable(address, 1).is_ok() {
            return Err("present");
        }
        let bytes = self.disk.span(range)?;
        self.vm
            .commit_image(self.base + page, PAGE, prot, &bytes)
            .map_err(|_| "commit")
    }
}

const BLOCK: usize = 256 << 10;
const MEMBER: usize = 512;

fn fixture(corrupt: bool) -> Probe<Cursor<Vec<u8>>> {
    let b = BLOCK as u32;
    let p = PAGE as u32;
    let plan = b * 2 + p + 24;
    let size = plan + 60;
    let mut body = vec![0x9d; (MEMBER + size as usize).next_multiple_of(512)];
    let file = &mut body[MEMBER..];
    file[..HEADER].fill(0);
    file[..8].copy_from_slice(&super::MAGIC);
    let words = [128, p, 64, 1, 3, 0, plan, size];
    for (dst, word) in file[8..].chunks_exact_mut(4).zip(words) {
        dst.copy_from_slice(&word.to_le_bytes());
    }
    let rows = [
        [0, 0, 2 * b, 2 * b, READ | EXEC],
        [2 * b + p + 7, 2 * b + 7, 207, p + 1, READ],
        [2 * b + 3 * p + 13, 2 * b + p + 13, 4, p + 1, READ | WRITE],
    ];
    for (dst, word) in file[plan as usize..]
        .chunks_exact_mut(4)
        .zip(rows.into_iter().flatten())
    {
        dst.copy_from_slice(&word.to_le_bytes());
    }
    let mut table = b"ORBRDY01".to_vec();
    table.extend_from_slice(&(body.len() as u64).to_le_bytes());
    table.resize(48, 0);
    for chunk in body.chunks(BLOCK) {
        table.extend_from_slice(&Sha256::digest(chunk));
    }
    let pin = format!("{} {:x}", body.len(), Sha256::digest(&table));
    if corrupt {
        body[BLOCK * 2 - 1] ^= 1;
    }
    table.extend_from_slice(&body);
    let disk = Window::begin(Cursor::new(table), &pin).unwrap();
    Probe::open(disk, MEMBER..MEMBER + size as usize).unwrap()
}

#[test]
fn sparse_directory_never_accepts_a_truncated_plan_or_unsupported_rights() {
    let mut p = fixture(false);
    let h = p.disk.span(MEMBER..MEMBER + HEADER).unwrap().into_owned();
    let size = super::word(&h, 36) as usize;
    for len in [0, 1, 59, 61] {
        assert!(read_directory(&h, size, |_| Ok(vec![0; len])).is_err());
    }
    let mut invalid = h;
    invalid[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(read_directory::<Vec<u8>>(&invalid, size, |_| panic!("unexpected read")).is_err());
    invalid[32..36].copy_from_slice(&((size as u32) & !7).to_le_bytes());
    assert!(read_directory::<Vec<u8>>(&invalid, size, |_| panic!("unexpected read")).is_err());
}

#[test]
fn corrupt_second_block_never_maps_the_first_part_of_a_page() {
    let mut p = fixture(true);
    let at = p.base + BLOCK as u64 - PAGE;
    assert_eq!(p.missing(at, EXEC), Err("digest"));
    let reads = p.disk.reads.len();
    assert!(p.vm.read(at, 1).is_err());
    assert!(!p.vm.executable_at(at + PAGE - 1));
    assert_eq!(p.missing(p.base, EXEC), Err("digest"));
    assert_eq!(p.disk.reads.len(), reads);
    assert!(p.vm.read(p.base, 1).is_err());
}

#[test]
fn only_valid_faults_map_once_and_preserve_prefix_bss_gaps_and_rights() {
    let mut p = fixture(false);
    let boundary = p.base + BLOCK as u64 - PAGE;
    let gap = p.base + BLOCK as u64 * 2;
    let ro = gap + PAGE;
    let rw = ro + 2 * PAGE;
    let reads = p.disk.reads.len();
    for a in [0, p.base - 1, p.base + p.image.end, u64::MAX] {
        assert_eq!(p.missing(a, READ), Err("address"));
    }
    for (a, access) in [
        (boundary, WRITE),
        (gap, EXEC),
        (rw, EXEC),
        (ro, WRITE),
        (ro, EXEC),
        (ro, 0),
        (ro, 3),
    ] {
        assert_eq!(p.missing(a, access), Err("permission"));
    }
    assert_eq!(p.missing(gap, WRITE), Ok(()));
    assert_eq!(p.vm.word(gap), Ok(0));
    assert_eq!(p.disk.reads.len(), reads);
    p.vm.page_probe = Some(|_, _, _, _| false);
    assert_eq!(p.missing(boundary, EXEC), Err("commit"));
    assert!(!p.vm.executable_at(boundary));
    p.vm.page_probe = None;
    assert_eq!(p.missing(boundary + PAGE - 1, EXEC), Ok(()));
    assert_eq!(
        p.vm.read(boundary, PAGE as usize).unwrap(),
        [0x9d; PAGE as usize]
    );
    assert!(p.vm.write(boundary, b"X").is_err());
    assert_eq!(p.missing(ro + 7, READ), Ok(()));
    assert_eq!(p.vm.read(ro, 215).unwrap()[213..], [0x9d, 0]);
    assert!(p.vm.write(ro, b"X").is_err());
    assert_eq!(p.missing(rw + 12, WRITE), Ok(()));
    assert_eq!(p.vm.read(rw, 17).unwrap(), [0x9d; 17]);
    assert_eq!(p.vm.read(rw + 17, 1024).unwrap(), [0; 1024]);
    assert_eq!(p.vm.write(rw, b"X"), Ok(()));
    let reads = p.disk.reads.len();
    assert_eq!(p.missing(rw, WRITE), Err("present"));
    assert_eq!(p.vm.read(rw, 1).unwrap(), b"X");
    assert_eq!(p.missing(rw + PAGE, READ), Ok(()));
    assert_eq!(
        p.vm.read(rw + PAGE, PAGE as usize).unwrap(),
        [0; PAGE as usize]
    );
    assert_eq!(p.disk.reads.len(), reads);
}

#[test]
#[ignore = "requires ORBITA_TELEGRAM_READY pointing at the exact pinned volume"]
fn all_primary_pages_match_the_fully_verified_desktop_loader() {
    use std::{env, fs};
    let path = env::var_os("ORBITA_TELEGRAM_READY").expect("pinned telegram.ready");
    let disk = Window::open(fs::File::open(&path).unwrap()).unwrap();
    // This extent is specific to the pinned Desktop 7.5.4 volume. The
    // fully verified Store below must independently resolve the same file.
    let extent = 75_679_744..75_679_744 + 279_234_536;
    let mut p = Probe::open(disk, extent.clone()).unwrap();
    let show = |label: &str, w: &Window<fs::File>| {
        std::println!(
            "stage={label} commands={} verified={} sector_bytes={}",
            w.reads.len(),
            w.verified,
            w.sector_bytes()
        );
    };
    show("directory", &p.disk);
    let image = p.image.addresses(p.base);
    p.missing(image.phdr, READ).unwrap();
    p.missing(image.entry, EXEC).unwrap();
    show("phdr_entry", &p.disk);

    let mut reference = Memory::default();
    {
        let volume = Arc::new(fs::read(&path).unwrap());
        let mut full = Telegram::new(volume.clone()).unwrap();
        assert!(full.mount().is_err());
        while !full.check_block().unwrap() {}
        let fs = full.mount().unwrap();
        let file = fs.file(COMMAND).unwrap();
        let at = volume.len() - p.disk.body_len() + extent.start;
        assert_eq!(file.as_ptr(), volume[at..].as_ptr());
        assert_eq!(file.len(), extent.len());
        let parsed = Image::parse(&file).unwrap();
        assert_eq!(parsed.interpreter, p.image.interpreter);
        let expected = parsed.load(&file, &mut reference).unwrap();
        assert_eq!(
            (image.base, image.end, image.entry, image.phdr, image.phnum),
            (
                expected.base,
                expected.end,
                expected.entry,
                expected.phdr,
                expected.phnum
            )
        );
    }
    // Exercise the same no_std page source that a stopped root can query.
    // Use an independent, initially cold index with no hard-coded extent.
    let (mut code, inventory) =
        crate::profile::TelegramDirectory::open_with_inventory(fs::File::open(&path).unwrap())
            .unwrap();
    assert_eq!(inventory, (4, 384));
    let mut complete_rx = 0;
    let mut counts = [0usize; 8];
    let (mut zero, mut tail, mut seam) = (0usize, 0usize, 0usize);
    let mut old = [0; PAGE as usize];
    let mut new = old;
    for page in (0..p.image.end).step_by(PAGE as usize) {
        let address = p.base + page;
        let (prot, r) = p.source(page);
        counts[prot as usize] += 1;
        if r.is_empty() {
            zero += 1;
        } else {
            tail += usize::from(r.len() < PAGE as usize);
            seam += usize::from(r.start % BLOCK + r.len() > BLOCK);
        }
        if address != down(image.phdr) && address != down(image.entry) {
            p.missing(address, READ).unwrap();
        }
        reference.copy_out(address, &mut old).unwrap();
        p.vm.copy_out(address, &mut new).unwrap();
        assert!(old == new, "page contents diverged");
        let authenticated = code.executable_pages(COMMAND, page..page + PAGE);
        if prot == (READ | EXEC) && r.len() == PAGE as usize {
            assert!(*authenticated.unwrap() == old, "RX page mismatch at {page}");
            complete_rx += 1;
        } else {
            assert!(authenticated.is_err(), "ineligible page at {page}");
        }
        assert_eq!(
            reference.writable(address, PAGE as usize),
            p.vm.writable(address, PAGE as usize)
        );
        assert_eq!(
            reference.executable_at(address),
            p.vm.executable_at(address)
        );
    }
    let (window, _) = code.into_parts();
    show("inventory_complete_rx", &window);
    assert_eq!(complete_rx, 40_923);
    assert!(window.sector_bytes() < window.body_len());
    show("all", &p.disk);
    let mut reads = p.disk.reads.clone();
    assert!(
        reads
            .iter()
            .all(|r| r.start % 512 == 0 && r.end % 512 == 0 && r.len() <= BLOCK + 512)
    );
    reads.sort_unstable_by_key(|r| r.start);
    let (mut last, mut unique) = (0, 0);
    for r in reads {
        unique += r.end.saturating_sub(r.start.max(last));
        last = r.end.max(last);
    }
    std::println!(
        "unique_sector_bytes={unique} mapped={} read={} writable={} executable={} zero={zero} partial={tail} cross_block={seam}",
        counts.iter().sum::<usize>(),
        counts[1],
        counts[3],
        counts[5]
    );
}

#[test]
#[ignore = "requires ORBITA_TELEGRAM_READY pointing at the exact pinned volume"]
fn startup_pages_of_the_program_and_its_linker_resolve_by_name_only() {
    use crate::profile::TelegramDirectory;
    use std::{env, fs};

    let path = env::var_os("ORBITA_TELEGRAM_READY").expect("pinned telegram.ready");
    let d = TelegramDirectory::open(fs::File::open(&path).unwrap()).unwrap();
    let (disk, index) = d.into_parts();
    // Share only the immutable input. Each invocation uses an independent
    // private root, so one simulated program cannot populate the other.
    let startup = |disk: Window<fs::File>, name: &str| {
        let mut p = Probe::open(disk, index.file(name).unwrap()).unwrap();
        let image = p.image.addresses(p.base);
        p.missing(image.phdr, READ).unwrap();
        if down(image.entry) != down(image.phdr) {
            p.missing(image.entry, EXEC).unwrap();
        }
        assert!(p.vm.executable_at(image.entry));
        assert!(p.vm.writable(image.entry, 1).is_err());
        assert!(p.vm.readable(image.phdr, 1).is_ok());
        std::println!(
            "startup={name} commands={} verified={} sector_bytes={}",
            p.disk.reads.len(),
            p.disk.verified,
            p.disk.sector_bytes()
        );
        let mut bytes = [0; PAGE as usize];
        p.vm.copy_out(down(image.entry), &mut bytes).unwrap();
        (p.disk, p.image.interpreter, (image.entry - p.base, bytes))
    };
    let (disk, loader, primary) = startup(disk, COMMAND);
    let loader = loader.unwrap();
    let (disk, nested, linker) = startup(disk, &loader);
    assert!(nested.is_none());
    assert!(disk.sector_bytes() < disk.body_len());

    let (mut checked, counts) =
        TelegramDirectory::open_with_inventory(fs::File::open(path).unwrap()).unwrap();
    assert_eq!(counts, (4, 384));
    // Both entry points lie in distinct complete pages in this pinned file.
    // Repeating the pair should require no second read of either block.
    for _ in 0..3 {
        for (name, (pc, expected)) in [(COMMAND, &primary), (loader.as_str(), &linker)] {
            let (entry, bytes) = checked.entry_page(name).unwrap();
            assert_eq!(entry, *pc);
            assert!(*bytes == *expected);
        }
    }
    let (window, _) = checked.into_parts();
    std::println!(
        "stage=inventory_and_both_entries commands={} verified={} sector_bytes={}",
        window.reads.len(),
        window.verified,
        window.sector_bytes()
    );
}
