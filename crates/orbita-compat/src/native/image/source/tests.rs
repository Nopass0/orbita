use super::*;
use crate::native::{Action, Console, Host, image};
use alloc::vec;

const HELLO: &[u8] = include_bytes!("../../../../tests/examples/hello.elf");
const USED: usize = 64 + 4 * 56;

fn validate<'a>(source: &'a [u8], used: usize, reply: &[u8]) -> Result<Program<'a>> {
    validate_plan(source, used, reply, None, 0)
}

// Output for the three loaded regions of tests/examples/hello.elf.
fn reply() -> Vec<u8> {
    let mut reply = Vec::from(*b"ORBRNG\x01\x01");
    for value in [
        0x401000u32, 4, 3, 0,
        0x400000, 0, 0x120, 0x120, 4,
        0x401000, 4096, 0x58, 0x58, 5,
        0x402000, 8192, 0x11, 0x11, 4,
    ] {
        reply.extend_from_slice(&value.to_le_bytes());
    }
    reply
}

struct Buffer([u8; 5120]);
impl Host for Buffer {
    fn read(&self, at: u64, len: usize) -> Option<&[u8]> {
        self.0.get(at as usize..)?.get(..len)
    }
    fn write(&mut self, at: u64, bytes: &[u8]) -> bool {
        self.0[at as usize..][..bytes.len()].copy_from_slice(bytes);
        true
    }
    fn random(&mut self, _: &mut [u8]) -> bool { panic!() }
    fn nanos(&self) -> u64 { panic!() }
    fn unix(&self) -> Option<u64> { panic!() }
}

fn console(version: &Arc<Vec<u8>>) -> Console {
    let mut c = Console::new(&Program::parse(HELLO).unwrap(), 101, 1000, 1000);
    assert!(c.allows_anonymous_memory());
    c.bind_source(version.clone()).unwrap();
    assert!(!c.allows_anonymous_memory());
    c
}

fn exchange(version: &Arc<Vec<u8>>, response: &[u8], used: usize) -> Console {
    let mut c = console(version);
    let mut data = Buffer([0xa5; 5120]);
    let next = (used - REQUEST) as u64;
    assert_eq!(c.linux(&mut data, 0, [0, 0, 64, 0, 0, 0]), Action::Resume(64));
    assert_eq!(c.linux(&mut data, 0, [0, 64, next, 0, 0, 0]), Action::Resume(next));
    assert_eq!(&data.0[..used], &version[..used]);
    assert!(data.0[used..].iter().all(|&x| x == 0xa5));
    let n = response.len() as u64;
    data.0[4096..][..response.len()].copy_from_slice(response);
    assert_eq!(c.linux(&mut data, 1, [1, 4096, n, 0, 0, 0]), Action::Resume(n));
    assert_eq!(c.linux(&mut data, 60, [0; 6]), Action::Exit(0));
    c
}

fn compare(version: Arc<Vec<u8>>, response: &[u8], used: usize) {
    let reference = image::import(&version).unwrap();
    let reference = image::read(&reference).unwrap();
    let c = exchange(&version, response, used);
    c.source_image(0, |image, consumed| {
        assert_eq!(consumed, used);
        assert!(Arc::ptr_eq(&version, &image.version()));
        let actual = image.program();
        assert_eq!(actual.entry(), reference.entry());
        assert_eq!(actual.phdr, reference.phdr);
        assert_eq!(actual.regions().len(), reference.regions().len());
        assert_eq!(actual.platform(), Platform::Linux);
        assert!(actual.imports().is_empty());
        for (a, b) in actual.regions().iter().zip(reference.regions()) {
            assert_eq!((a.address(), a.length(), a.rights()), (b.address(), b.length(), b.rights()));
            let (leading, bytes) = a.initial();
            assert!(matches!(a.data, Cow::Borrowed(_)));
            assert!(bytes.is_empty() || version.as_ptr_range().contains(&bytes.as_ptr()));
            if b.data().is_empty() {
                assert!(bytes.is_empty());
            } else {
                assert!(b.data()[..leading as usize].iter().all(|&x| x == 0));
                assert_eq!(bytes, &b.data()[leading as usize..]);
            }
        }
        let stack = |p: &Program<'_>| p.stack(b"cmd\0arg\0", b"LANG=C\0", 1000, 1000, Some([7; 16])).unwrap();
        assert_eq!(stack(actual).data(), stack(&reference).data());
    }).unwrap();
    assert_eq!(Arc::strong_count(&version), 1);
}

#[test]
fn only_requested_input_reaches_user_mode_and_regions_are_borrowed() {
    compare(Arc::new(HELLO.to_vec()), &reply(), USED);
}

#[test]
fn malformed_or_oversized_reply_cannot_publish_a_single_mapping() {
    let response = reply();
    for n in 0..response.len() {
        assert!(validate(HELLO, USED, &response[..n]).is_err());
    }
    for (offset, value) in [
        (0, 0), (8, 0x400001), (8, 0x401058), (12, 3), (12, 65), (16, 49), (20, 1),
        (24, 0), (24, 0x400001), (28, 4096), (32, 0x11f), (36, 0), (40, 6),
        (44, 0x400000), (44, END as u32), (48, 0), (48, 4097), (48, u32::MAX),
        (52, 0x59), (56, 0x59), (60, 7), (60, 6), (60, 1),
        (64, 0x401000), (68, 4096), (68, 0xffff_f000), (76, crate::MAX_IMAGE as u32),
    ] {
        let mut bad = response.clone();
        bad[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        assert!(validate(HELLO, USED, &bad).is_err(), "field {offset} value {value}");
    }
    assert!(validate(HELLO, USED + 1, &response).is_err());
    assert!(validate(&HELLO[..8192], USED, &response).is_err());
    assert!(validate(&vec![0; crate::MAX_FILE + 1], USED, &response).is_err());
    let mut nested = HELLO.to_vec();
    nested[4096..4100].copy_from_slice(&HELLO[..4]);
    assert!(validate(&nested, USED, &response).is_err());
}

// Shift both executable and writable data inside their own pages. The
// original payload stays identical, with nonzero file padding on either side.
fn shifted() -> (Vec<u8>, Vec<u8>) {
    let mut file = HELLO.to_vec();
    let mut response = reply();
    file.resize(0x2252, 0x7d);
    file[0x1000..0x2000].fill(0x7d);
    file[0x1025..0x107d].copy_from_slice(&HELLO[0x1000..0x1058]);
    file[0x2240..0x2251].copy_from_slice(&HELLO[0x2000..0x2011]);
    for (at, value) in [
        (24, 0x401025u64), (120 + 8, 0x1025), (120 + 16, 0x401025),
        (176 + 8, 0x2240), (176 + 16, 0x402240), (176 + 40, 0xe10),
    ] {
        file[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    file[176 + 4] = 6;
    for (at, value) in [
        (8, 0x401025u32), (44, 0x401025), (48, 0x1025),
        (64, 0x402240), (68, 0x2240), (76, 0xe10), (80, 6),
    ] {
        response[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    (file, response)
}

#[test]
fn private_unaligned_pages_match_the_importer_without_padding_or_bss_copies() {
    let (file, response) = shifted();
    let program = validate(&file, USED, &response).unwrap();
    let code = &program.regions()[1];
    let data = &program.regions()[2];
    assert_eq!((code.address(), code.length(), code.rights()), (0x401000, PAGE, 5));
    assert_eq!(code.initial(), (0x25, &HELLO[0x1000..0x1058]));
    assert_eq!((data.address(), data.length(), data.rights()), (0x402000, 2 * PAGE, 3));
    assert_eq!(data.initial(), (0x240, &HELLO[0x2000..0x2011]));
    assert!(!program.address_space().allows(0x401025, 1, true));
    assert!(program.address_space().allows(0x402240, 0xe10, true));
    compare(Arc::new(file), &response, USED);
}

#[test]
fn reject_prefix_entry_overlaps_bad_page_offsets_and_shifted_image_overflows() {
    let (file, response) = shifted();
    for (at, value) in [
        (8, 0x401000u32), (8, 0x401024), (8, 0x40107d), (8, 0x402240),
        (44, 0x401026), (48, 0x1026), (64, 0x401240), (68, 0x2241),
        (64, END as u32 - 4096 + 0x240), (76, crate::MAX_IMAGE as u32 - 8192),
        (76, u32::MAX), (80, 7),
    ] {
        let mut bad = response.clone();
        bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert!(validate(&file, USED, &bad).is_err(), "field {at} value {value}");
    }
    let mut bad = response;
    bad[24..28].copy_from_slice(&0x400040u32.to_le_bytes());
    bad[28..32].copy_from_slice(&64u32.to_le_bytes());
    assert!(validate(&file, USED, &bad).is_err());
}

#[test]
fn wrong_pipe_order_or_size_wrong_status_and_short_io_revoke_the_plan() {
    let version = Arc::new(HELLO.to_vec());
    for (nr, args) in [
        (0, [1, 0, 64, 0, 0, 0]), (0, [0, 0, 65, 0, 0, 0]), (1, [0; 6]),
        (2, [0; 6]), (9, [0, 4096, 3, 0x22, u64::MAX, 0]), (11, [0; 6]), (39, [0; 6]), (60, [0; 6]),
    ] {
        let mut c = console(&version);
        assert_eq!(c.linux(&mut Buffer([0; 5120]), nr, args), Action::Exit(126));
        assert!(c.source_image(0, |_, _| panic!()).is_err());
    }
    let mut g = Gate::default();
    assert!(g.accept(0, [0, 0, 64, 0, 0, 0]));
    assert!(!g.accept(0, [0, 0, 56 * 65, 0, 0, 0]));
    assert!(!g.accept(0, [0, 0, 64, 0, 0, 0]));
    for n in [0, 43, MAX_REPLY as u64 + 1] {
        let mut g = Gate::default();
        assert!(g.accept(0, [0, 0, 64, 0, 0, 0]));
        assert!(g.accept(0, [0, 0, 224, 0, 0, 0]));
        assert!(!g.accept(1, [1, 4096, n, 0, 0, 0]));
    }
    let c = exchange(&version, &reply(), USED);
    assert!(c.source_image(139, |_, _| panic!()).is_err());
    let mut c = exchange(&version, &reply(), USED);
    assert_eq!(c.linux(&mut Buffer([0; 5120]), 60, [0; 6]), Action::Exit(126));
    assert!(c.source_image(0, |_, _| panic!()).is_err());
    let short = Arc::new(HELLO[..90].to_vec());
    let mut c = console(&short);
    let mut data = Buffer([0; 5120]);
    assert_eq!(c.linux(&mut data, 0, [0, 0, 64, 0, 0, 0]), Action::Resume(64));
    assert_eq!(c.linux(&mut data, 0, [0, 64, 224, 0, 0, 0]), Action::Resume(26));
    let response = reply();
    data.0[..response.len()].copy_from_slice(&response);
    let n = response.len() as u64;
    assert_eq!(c.linux(&mut data, 1, [1, 0, n, 0, 0, 0]), Action::Resume(n));
    assert_eq!(c.linux(&mut data, 60, [0; 6]), Action::Exit(0));
    assert!(c.source_image(0, |_, _| panic!()).is_err());
}

#[cfg(feature = "storage")]
#[test]
fn only_active_home_owner_and_explicit_executable_inode_and_version() {
    use orbita_fs::{AccessRequest, BlockSize, DesktopFiles, FsCapabilities, MemoryVolume, VolumeId};
    let path = "/home/user/program";
    let mut fs = MemoryVolume::new(VolumeId(9), BlockSize(512), 512, FsCapabilities {
        block_size: BlockSize(512), features: &[],
    });
    fs.create_dir_all("/home/user").unwrap();
    fs.create_file_path(path, HELLO).unwrap();
    let version = fs.file_version(path).unwrap();
    let mode = |fs: &mut MemoryVolume, bits| {
        let mut home = DesktopFiles::bind(fs, 1000).unwrap();
        let h = home.open(path, AccessRequest::NONE, None, false, false, false).unwrap();
        home.chmod(h, bits).unwrap();
    };
    mode(&mut fs, 0o700);
    authorize(&mut fs, 1000, path, &version).unwrap();
    fs.create_symlink_path("/home/user/link", path).unwrap();
    for p in ["/home/user/link", "/home/user/../user/program", "/pkg/program", "/home/user/program.orbimg"] {
        assert!(authorize(&mut fs, 1000, p, &version).is_err());
    }
    for uid in [0, 1001] {
        assert!(authorize(&mut fs, uid, path, &version).is_err());
    }
    for bits in [0o400, 0o100, 0] {
        mode(&mut fs, bits);
        assert!(authorize(&mut fs, 1000, path, &version).is_err());
    }
    mode(&mut fs, 0o700);
    let same_bytes = Arc::new(HELLO.to_vec());
    assert!(authorize(&mut fs, 1000, path, &same_bytes).is_err());
    fs.install_version(path, same_bytes.clone()).unwrap();
    assert!(authorize(&mut fs, 1000, path, &version).is_err());
    mode(&mut fs, 0o700);
    authorize(&mut fs, 1000, path, &same_bytes).unwrap();
}

fn relative_reply() -> Vec<u8> {
    let mut plan = Vec::from(*b"ORBRNG\x01\x01");
    for word in [
        0x1000u32, 4, 3, 1,
        0, 0, 0x120, 0x120, 4,
        0x1000, 4096, 0x58, 0x58, 5,
        0x2000, 8192, 0x80, 0x120, 6,
    ] {
        plan.extend_from_slice(&word.to_le_bytes());
    }
    plan
}

fn relative_exchange(source: &Arc<Vec<u8>>, at: u64, reply: &[u8]) -> Console {
    let mut c = console(source);
    let mut data = Buffer([0xa5; 5120]);
    assert_eq!(c.linux(&mut data, 0, [0, 0, 64, 0, 0, 0]), Action::Resume(64));
    assert_eq!(c.linux(&mut data, 0, [0, 64, 224, 0, 0, 0]), Action::Resume(224));
    assert_eq!(c.linux(&mut data, 17, [0, 0, 32, at, 0, 0]), Action::Resume(32));
    assert_eq!(c.source_extra_bytes(), 32);
    assert_eq!(&data.0[..32], &source[at as usize..][..32]);
    assert_eq!(&data.0[32..USED], &source[32..USED]);
    assert!(data.0[USED..].iter().all(|&b| b == 0xa5));
    data.0[4096..][..reply.len()].copy_from_slice(reply);
    let n = reply.len() as u64;
    assert_eq!(c.linux(&mut data, 1, [1, 4096, n, 0, 0, 0]), Action::Resume(n));
    assert_eq!(c.linux(&mut data, 60, [0; 6]), Action::Exit(0));
    c
}

#[test]
fn relative_plan_is_biased_once_keeps_the_same_bytes_and_accepts_only_readonly_relro() {
    let version = Arc::new((0..0x2080).map(|i| (i % 251) as u8).collect());
    for offset in [0x2000, 0x2060] {
        let console = relative_exchange(&version, offset, &relative_reply());
        console.source_image(0, |image, used| {
            assert_eq!(used, USED);
            assert!(Arc::ptr_eq(&version, &image.version()));
            let program = image.program();
            assert_eq!(program.entry(), PIE_LOAD + 0x1000);
            assert_eq!(program.phdr, Some((PIE_LOAD + 64, 4)));
            let [first, code, data] = program.regions() else { panic!() };
            assert_eq!(first.initial(), (64, &version[64..USED]));
            assert_eq!(code.data().as_ptr(), version[4096..].as_ptr());
            assert_eq!(data.initial(), (0, &version[8192..]));
            assert_eq!(data.data().as_ptr(), version[8192..].as_ptr());
            let mut space = program.address_space();
            assert!(!space.allows(LOW, 1, false));
            assert!(!space.allows(code.address(), 1, true));
            assert!(!space.seal(code.address(), PAGE));
            assert!(space.allows(data.address(), 1, true));
            assert!(space.seal(data.address(), PAGE));
            assert!(!space.allows(data.address(), 1, true));
            assert!(!space.seal(data.address(), PAGE));
        }).unwrap();
    }
    assert_eq!(Arc::strong_count(&version), 1);
}

#[test]
fn relative_plan_needs_a_real_extra_read_in_one_complete_private_data_span() {
    let file = Arc::new(vec![0x2a; 0x2200]);
    let plan = relative_reply();
    assert!(exchange(&file, &plan, USED).source_image(0, |_, _| panic!()).is_err());
    for at in [0x1000, 0x1ff8, 0x2068, 0x2080] {
        let c = relative_exchange(&file, at, &plan);
        assert!(c.source_image(0, |_, _| panic!()).is_err());
    }
    for (at, value) in [
        (8, 0), (8, u32::MAX), (20, 0), (20, 2), (24, 4096), (28, 4096), (40, 5),
        (44, u32::MAX), (60, 7), (64, PIE_SPAN as u32), (68, 4096), (72, 31),
        (76, crate::MAX_IMAGE as u32), (80, 4), (80, 7),
    ] {
        let mut wrong = plan.clone();
        wrong[at..at + 4].copy_from_slice(&value.to_le_bytes());
        let c = relative_exchange(&file, 0x2000, &wrong);
        assert!(c.source_image(0, |_, _| panic!()).is_err(), "field {at}");
    }
}

#[test]
fn extra_read_is_bounded_single_use_and_never_changes_the_prefix_cursor() {
    let bytes = Arc::new(vec![0x5a; 8192]);
    let input = (bytes.clone(), USED);
    let open = || {
        let mut g = Gate::default();
        assert!(g.accept(0, [0, 0, 64, 0, 0, 0]));
        assert!(g.accept(0, [0, 64, 224, 0, 0, 0]));
        g
    };
    let allowed = [0, 0, 32, 8160, 0, 0];
    assert!(!Gate::default().read_extra(Some(&input), allowed, |_| panic!()));
    assert!(!open().read_extra(None, allowed, |_| panic!()));
    assert!(!open().read_extra(Some(&(bytes.clone(), USED - 1)), allowed, |_| panic!()));
    let mut failed = open();
    assert!(!failed.read_extra(Some(&input), allowed, |_| false));
    assert!(!failed.accept(1, [1, 4096, 84, 0, 0, 0]));
    for (fd, n, at) in [
        (1, 32, 8160), (0, 32, 280), (0, 32, 289), (0, 0, 8160), (0, 16, 8160),
        (0, 33, 8160), (0, 3600, 4096), (0, 32, 8168), (0, 32, u64::MAX - 7),
    ] {
        let mut g = open();
        assert!(!g.read_extra(Some(&input), [fd, 0, n, at, 0, 0], |_| panic!()));
        assert!(!g.read_extra(Some(&input), allowed, |_| panic!()));
    }
    for args in [allowed, [0, 0, 3584, USED as u64, 0, 0]] {
        let mut g = open();
        assert!(g.read_extra(Some(&input), args, |data| data.len() == args[2] as usize));
        assert_eq!(g.input, USED);
        assert!(!g.read_extra(Some(&input), args, |_| panic!()));
        assert!(!g.accept(1, [1, 4096, 84, 0, 0, 0]));
    }
}

#[cfg(feature = "source-dynamic")]
#[test]
fn linked_reader_requires_exact_exclusive_fields_and_separate_entry() {
    let version = Arc::new(vec![0xa4; 0x2100]);
    let fields = [(28, 288), (10, 318), (16, 328), (48, 344)];
    let exchange = |profile: u32, n: usize, first: u32| {
        let mut c = console(&version);
        let mut data = Buffer([0; 5120]);
        assert_eq!(c.linux(&mut data, 0, [0, 0, 64, 0, 0, 0]), Action::Resume(64));
        assert_eq!(c.linux(&mut data, 0, [0, 64, 224, 0, 0, 0]), Action::Resume(224));
        assert_eq!(c.linux(&mut data, 17, [0, 0, 32, 8192, 0, 0]), Action::Resume(32));
        for &(len, at) in &fields[..n] {
            assert_eq!(c.linux(&mut data, 17, [0, 0, len, at, 0, 0]), Action::Resume(len));
        }
        let mut reply = relative_reply();
        for (at, word) in [(20, profile), (32, first), (36, first)] {
            reply[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        data.0[4096..][..reply.len()].copy_from_slice(&reply);
        let len = reply.len() as u64;
        assert_eq!(c.linux(&mut data, 1, [1, 4096, len, 0, 0, 0]), Action::Resume(len));
        assert_eq!(c.linux(&mut data, 60, [0; 6]), Action::Exit(0));
        c
    };
    let c = exchange(2, 4, 392);
    assert_eq!(c.source_extra_bytes(), 32 + 28 + 10 + 16 + 48);
    c.source_launch(0, |launch, used| {
        assert_eq!(used, USED);
        assert!(Arc::ptr_eq(&version, &launch.version()));
        assert_eq!(launch.regions(), 3);
        let Launch::Linked(main) = launch else { panic!() };
        assert_eq!(main.imports(), 1);
        assert_eq!(main.auxiliary(), (main.origin() + 64, 4));
        let [first, code, data] = main.program().regions() else { panic!() };
        assert_eq!(first.initial(), (64, &version[64..392]));
        assert_eq!(code.data().as_ptr(), version[4096..].as_ptr());
        assert_eq!(data.rights(), 3);
    }).unwrap();
    assert!(exchange(2, 4, 392).source_image(0, |_, _| panic!()).is_err());
    for n in 0..4 {
        assert!(exchange(2, n, 392).source_launch(0, |_, _| panic!()).is_err());
    }
    for profile in [0, 1, 3, u32::MAX] {
        assert!(exchange(profile, 4, 392).source_launch(0, |_, _| panic!()).is_err());
    }
    assert!(exchange(2, 4, 391).source_launch(0, |_, _| panic!()).is_err());
    assert_eq!(Arc::strong_count(&version), 1);
}

#[cfg(feature = "source-dynamic")]
#[test]
fn linked_positional_fields_cannot_overlap_repeat_or_escape_the_source() {
    let input = (Arc::new(vec![0; 0x2100]), USED);
    let fields = [(32, 8192), (28, 288), (10, 318), (16, 328), (48, 344)];
    let prefix = |count: usize| {
        let mut g = Gate::default();
        assert!(g.accept(0, [0, 0, 64, 0, 0, 0]));
        assert!(g.accept(0, [0, 64, 224, 0, 0, 0]));
        for &(len, at) in &fields[..count] {
            assert!(g.read_extra(Some(&input), [0, 0, len, at, 0, 0], |_| true));
        }
        g
    };
    for (before, len, at) in [
        (1, 10, 288), (1, 28, 287), (1, 28, 8165), (1, 28, u64::MAX),
        (2, 10, 315), (2, 10, 299), (2, 11, 318), (2, 28, 318),
        (3, 16, 327), (3, 16, 329), (4, 16, 343), (4, 16, 345),
        (4, 0, 344), (4, 1040, 344), (4, 15, 344), (5, 16, 392),
    ] {
        let mut g = prefix(before);
        assert!(!g.read_extra(Some(&input), [0, 0, len, at, 0, 0], |_| panic!()));
        assert!(!g.accept(1, [1, 4096, 84, 0, 0, 0]));
    }
    for (index, (len, at)) in fields.into_iter().enumerate() {
        let mut g = prefix(index);
        assert!(!g.read_extra(Some(&input), [0, 0, len, at, 0, 0], |_| false));
        assert!(!g.accept(1, [1, 4096, 84, 0, 0, 0]));
    }
}

#[cfg(feature = "source-dynamic")]
#[test]
fn packed_metadata_requires_the_catalog_and_excludes_extra_reads() {
    let input = (Arc::new(vec![0; 0x2100]), USED);
    for len in [31, 32, 328, 3584, 3585] {
        let mut g = Gate::default();
        assert!(g.accept(0, [0, 0, 64, 0, 0, 0]));
        assert!(g.accept(0, [0, 64, 224, 0, 0, 0]));
        for (n, at) in [(32, 8192), (28, 288)] {
            assert!(g.read_extra(Some(&input), [0, 0, n, at, 0, 0], |_| true));
        }
        let valid = cfg!(feature = "source-catalog") && (32..=3584).contains(&len);
        let packed = [0, 0, len, 320, 0, 0];
        assert_eq!(g.read_extra(Some(&input), packed, |_| valid), valid);
        assert!(!g.read_extra(Some(&input), [0, 0, 16, 4096, 0, 0], |_| panic!()));
        assert!(!g.accept(1, [1, 4096, 84, 0, 0, 0]));
    }
}

#[cfg(feature = "source-dynamic")]
#[test]
fn moved_literal_is_only_the_first_28_bytes_and_never_overlaps_the_table() {
    let input = (Arc::new(vec![0; 0x6000]), USED);
    for (at, n) in [(8192, 28), (8223, 28), (8224, 27), (8224, 29), (8224, 28)] {
        let mut g = Gate::default();
        assert!(g.accept(0, [0, 0, 64, 0, 0, 0]));
        assert!(g.accept(0, [0, 64, 224, 0, 0, 0]));
        assert!(g.read_extra(Some(&input), [0, 0, 32, 8192, 0, 0], |_| true));
        let valid = cfg!(feature = "source-window") && n == 28 && at == 8224;
        assert_eq!(g.read_extra(Some(&input), [0, 0, n, at, 0, 0], |_| valid), valid);
        assert!(!g.read_extra(Some(&input), [0, 0, 32, 0x4000, 0, 0], |_| panic!()));
        assert!(!g.accept(1, [1, 0, 124, 0, 0, 0]));
    }
}

#[cfg(feature = "source-window")]
#[test]
fn moved_literal_requires_the_fifth_fully_initialized_data_span() {
    let version = Arc::new(vec![0x27; 0x6000]);
    let exchange = |at: u64, table: u64, flags: u32, memory: u32| {
        let mut c = console(&version);
        let mut data = Buffer([0; 5120]);
        assert_eq!(c.linux(&mut data, 0, [0, 0, 64, 0, 0, 0]), Action::Resume(64));
        assert_eq!(c.linux(&mut data, 0, [0, 64, 280, 0, 0, 0]), Action::Resume(280));
        for (n, off) in [(32, table), (28, at), (320, 400)] {
            assert_eq!(c.linux(&mut data, 17, [0, 0, n, off, 0, 0]), Action::Resume(n));
        }
        let mut reply = Vec::from(*b"ORBRNG\x01\x01");
        for field in [
            0x1000, 5, 5, 3 | (0xc001 << 8),
            0, 0, 1024, 1024, 4,
            0x1000, 4096, 64, 64, 5,
            0x2000, 8192, 128, 160, 6,
            0x4000, 12288, 64, 64, 6,
            0x6000, 16384, 2704, memory, flags,
        ] {
            reply.extend_from_slice(&field.to_le_bytes());
        }
        data.0[4096..][..reply.len()].copy_from_slice(&reply);
        let len = reply.len() as u64;
        assert_eq!(c.linux(&mut data, 1, [1, 4096, len, 0, 0, 0]), Action::Resume(len));
        assert_eq!(c.linux(&mut data, 60, [0; 6]), Action::Exit(0));
        c.source_launch(0, |launch, _| {
            let Launch::Linked(main) = launch else { panic!() };
            assert_eq!(main.imports(), 0xc001);
        })
    };
    assert!(exchange(16384 + 2640, 8192, 6, 2704).is_ok());
    assert!(exchange(16384 + 2676, 8192, 6, 2704).is_ok());
    for at in [8224, 12288, 16383, 16384 + 2677] {
        assert!(exchange(at, 8192, 6, 2704).is_err());
    }
    assert!(exchange(16384 + 2640, 16384, 6, 2704).is_err());
    assert!(exchange(16384 + 2640, 8192, 4, 2704).is_err());
    assert!(exchange(16384 + 2640, 8192, 6, 2705).is_err());
}

#[cfg(feature = "source-catalog")]
#[test]
fn packed_reply_requires_a_known_mask_and_the_original_read_only_interval() {
    let version = Arc::new(vec![0x27; 0x2100]);
    let exchange = |profile: u32, n: u64, first: u32| {
        let mut c = console(&version);
        let mut data = Buffer([0; 5120]);
        assert_eq!(c.linux(&mut data, 0, [0, 0, 64, 0, 0, 0]), Action::Resume(64));
        assert_eq!(c.linux(&mut data, 0, [0, 64, 224, 0, 0, 0]), Action::Resume(224));
        for (len, at) in [(32, 8192), (28, 288), (n, 320)] {
            assert_eq!(c.linux(&mut data, 17, [0, 0, len, at, 0, 0]), Action::Resume(len));
        }
        let mut reply = relative_reply();
        for (at, word) in [(20, profile), (32, first), (36, first)] {
            reply[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        data.0[4096..][..reply.len()].copy_from_slice(&reply);
        let len = reply.len() as u64;
        assert_eq!(c.linux(&mut data, 1, [1, 4096, len, 0, 0, 0]), Action::Resume(len));
        assert_eq!(c.linux(&mut data, 60, [0; 6]), Action::Exit(0));
        c
    };
    for mask in [0x1001, 0x2001, 0x3fff, 0x4001, 0x8001, 0xc001, 0xffff] {
        let result = exchange(3 | mask << 8, 328, 648).source_launch(0, |launch, _| {
            let Launch::Linked(main) = launch else { panic!() };
            assert_eq!(main.imports(), mask as u16);
        });
        assert_eq!(result.is_ok(), cfg!(feature = "source-window"));
    }
    for mask in [3, 0x101, 0xfff] {
        let profile = 3 | mask << 8;
        let c = exchange(profile, 328, 648);
        assert_eq!(c.source_extra_bytes(), 32 + 28 + 328);
        c.source_launch(0, |launch, used| {
            let Launch::Linked(main) = launch else { panic!() };
            assert_eq!(main.imports(), mask as u16);
            assert_eq!(used, USED);
            assert!(Arc::ptr_eq(&version, &main.version()));
        }).unwrap();
        assert!(exchange(profile, 328, 648).source_image(0, |_, _| panic!()).is_err());
        assert!(exchange(profile, 328, 647).source_launch(0, |_, _| panic!()).is_err());
        assert!(exchange(profile, 10, 648).source_launch(0, |_, _| panic!()).is_err());
    }
    for profile in [0, 1, 2, 3, 0x103, 0x203, 0x301, 0x307, 0x0100_0103, u32::MAX] {
        assert!(exchange(profile, 328, 648).source_launch(0, |_, _| panic!()).is_err());
    }
    assert_eq!(Arc::strong_count(&version), 1);
}
