//! Extend copies of the in-tree Win64 console sample with initialized and
//! zero-filled data. No host test executes the file's instructions.
use super::*;
use crate::{Task, native::image};
use alloc::{sync::Arc, vec::Vec};

const HELLO: &[u8] = include_bytes!("../../../tests/examples/hello.exe");
const IMAGE: u64 = 0x1_4000_0000;
const VALUE: u64 = 0x1a2b_3c4d_5e6f_0708;

fn set32(b: &mut [u8], at: usize, value: u32) {
    b[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
fn set64(b: &mut [u8], at: usize, value: u64) {
    b[at..at + 8].copy_from_slice(&value.to_le_bytes());
}
fn get64(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

fn fixture() -> Vec<u8> {
    let mut b = HELLO.to_vec();
    assert_eq!(b.len(), 0x800);
    assert_eq!(&b[0x180..0x185], b".text");
    assert_eq!(&b[0x1a8..0x1ae], b".rdata");
    assert_eq!(get64(&b, 0xa8), IMAGE);
    b.resize(0xa00, 0);
    b[0x7e..0x80].copy_from_slice(&3u16.to_le_bytes());
    set32(&mut b, 0xc8, 0x4000);
    set32(&mut b, 0x1b0, 0x200);
    b[0x1d0..0x1d5].copy_from_slice(b".data");
    set32(&mut b, 0x1d8, 0x240);
    set32(&mut b, 0x1dc, 0x3000);
    set32(&mut b, 0x1e0, 0x200);
    set32(&mut b, 0x1e4, 0x800);
    set32(&mut b, 0x1f4, 0xc000_0040);
    set32(&mut b, 0x148, 0x2100);
    set32(&mut b, 0x14c, 40);
    set64(&mut b, 0x700, IMAGE + 0x3020);
    set64(&mut b, 0x708, IMAGE + 0x3030);
    set64(&mut b, 0x710, IMAGE + 0x3000);
    set64(&mut b, 0x718, IMAGE + 0x2128);
    set32(&mut b, 0x720, 4096);
    set32(&mut b, 0x724, 14 << 20);
    set32(&mut b, 0x800, u32::MAX);
    set64(&mut b, 0x820, VALUE);
    set64(&mut b, 0x828, IMAGE + 0x1000);
    // Four directory pointers, then one pointer in the template.
    set32(&mut b, 0x128, 0x2140);
    set32(&mut b, 0x12c, 28);
    set32(&mut b, 0x740, 0x2000);
    set32(&mut b, 0x744, 16);
    set32(&mut b, 0x748, 0xa108_a100);
    set32(&mut b, 0x74c, 0xa118_a110);
    set32(&mut b, 0x750, 0x3000);
    set32(&mut b, 0x754, 12);
    set32(&mut b, 0x758, 0xa028);
    b
}

#[test]
fn direct_console_keeps_the_original_pe_and_rebuilds_identical_private_tls() {
    let source = Arc::new(fixture());
    let saved = image::import(&source).unwrap();
    let expected = image::read(&saved).unwrap();
    image::prepare(&source, |image| {
        assert!(Arc::ptr_eq(&image.version(), &source));
        let plan = image.program();
        assert_eq!(plan.thread_environment(), Some(TEB));
        assert_eq!(plan.regions().len(), expected.regions().len());
        for (a, b) in plan.regions().iter().zip(expected.regions()) {
            assert_eq!((a.address(), a.length(), a.rights()), (b.address(), b.length(), b.rights()));
            assert_eq!(a.data(), b.data());
        }
    })
    .unwrap();
    assert_eq!(source.as_slice(), fixture());
}

#[test]
fn pe_and_saved_image_rebuild_private_static_data_after_relocation() {
    let source = fixture();
    let original = source.clone();
    let task = Task::new("tls.exe", source.clone(), &[]).unwrap();
    assert_eq!(task.inspect().unwrap().regions, 5);
    assert_eq!(task.clone().run_inline().unwrap_err(), Error::Subsystem);
    let pe = Program::parse(&source).unwrap();
    let mut encoded = image::import(&source).unwrap();
    assert_eq!(source, original);
    assert_eq!(&encoded[..8], &image::MAGIC);
    assert_eq!(encoded[8], 4);
    assert_eq!(encoded[16], 4);
    assert_eq!(&encoded[24..32], &0x2100u64.to_le_bytes());
    assert_eq!(
        encoded
            .windows(8)
            .filter(|w| *w == VALUE.to_le_bytes())
            .count(),
        1
    );
    let saved = image::read(&encoded).unwrap();
    let mut another = image::read(&encoded).unwrap();
    let reviewed = task.native_program().unwrap().unwrap();
    for program in [&pe, &saved, &another, &reviewed] {
        assert_eq!(program.thread_environment(), Some(TEB));
        assert_eq!(program.regions().len(), 5);
        let user = &program.regions()[4];
        assert_eq!(user.address(), TEB);
        assert_eq!(user.rights(), 3);
        assert_eq!(user.length(), PREFIX as u64 + 2 * PAGE);
        assert_eq!(user.data().len(), PREFIX + 16);
        assert_eq!(get64(user.data(), 8), STACK_BASE + STACK_SIZE);
        assert_eq!(get64(user.data(), 16), STACK_BASE);
        assert_eq!(get64(user.data(), 0x30), TEB);
        assert_eq!(get64(user.data(), 0x58), VECTOR);
        assert_eq!(get64(user.data(), (VECTOR - TEB) as usize), BLOCK);
        assert_eq!(get64(user.data(), PREFIX), VALUE);
        assert_eq!(get64(user.data(), PREFIX + 8), BASE + 0x1000);
        assert_eq!(&program.regions()[3].data()[..4], &[0; 4]);
        let space = program.address_space();
        assert!(space.allows(TEB, user.length() as usize, true));
        assert!(!space.allows(TEB - 1, 1, false));
        assert!(!space.allows(TEB + user.length(), 1, true));
        assert!(!space.allows(BASE + 0x2100, 40, true));
    }
    another.regions[4].data.to_mut()[PREFIX] = 0;
    assert_eq!(get64(saved.regions()[4].data(), PREFIX), VALUE);
    // An old profile with an auxiliary RVA is not an alternate entry route.
    set32(&mut encoded, 8, 3);
    assert!(image::read(&encoded).is_err());
    assert_eq!(Program::parse(HELLO).unwrap().thread_environment(), None);
    assert_eq!(image::import(HELLO).unwrap()[8], 3);
}

#[test]
fn zero_callback_address_and_zero_fill_index_are_supported() {
    let mut b = fixture();
    set64(&mut b, 0x710, IMAGE + 0x3200);
    set64(&mut b, 0x718, 0);
    set32(&mut b, 0x74c, 0xa110);
    set32(&mut b, 0x720, (MAX_BLOCK - 16) as u32);
    let encoded = image::import(&b).unwrap();
    let p = image::read(&encoded).unwrap();
    assert_eq!(p.regions()[3].data().len(), 512);
    assert!(p.address_space().allows(BASE + 0x3200, 4, true));
    assert_eq!(p.regions()[4].length(), (PREFIX + MAX_BLOCK) as u64);
}

#[test]
fn never_skip_an_initializer_or_admit_a_missing_or_writable_directory() {
    let mut callback = fixture();
    set64(&mut callback, 0x728, IMAGE + 0x1000);
    assert!(matches!(Plan::read(&callback), Err(Error::Subsystem)));
    assert!(matches!(image::import(&callback), Err(Error::Subsystem)));
    let task = Task::new("tls.exe", callback, &[]).unwrap();
    assert!(matches!(task.native_program(), Some(Err(Error::Subsystem))));
    let mut bad32 = include_bytes!("../../../tests/examples/hello32.exe").to_vec();
    set32(&mut bad32, 0x138, 0x2000);
    set32(&mut bad32, 0x13c, 24);
    assert!(matches!(Plan::read(&bad32), Err(Error::Subsystem)));
    for (at, value) in [
        (0x148, 0),
        (0x148, 0x2101),
        (0x148, 0x21e0),
        (0x14c, 0),
        (0x14c, 39),
        (0x14c, 41),
        (0x1cc, 0xc000_0040), // writable directory
        (0x1f4, 0x4000_0040), // immutable index
        (0x720, u32::MAX),
        (0x720, (MAX_BLOCK - 15) as u32),
        (0x724, 1),
        (0x724, 15 << 20),
        (0x748, 0xa108_0000), // missing pointer relocation
        (0x74c, 0xa110),      // missing callback address relocation
    ] {
        let mut b = fixture();
        set32(&mut b, at, value);
        assert!(image::import(&b).is_err(), "offset {at:x} value {value:x}");
    }
    for (at, value) in [
        (0x700, 0),
        (0x700, IMAGE + 0x3030),
        (0x700, IMAGE + 0x3040),
        (0x700, IMAGE + 0x3000), // aliases index
        (0x708, u64::MAX),
        (0x708, IMAGE + 0x3210), // partially uninitialized template
        (0x710, IMAGE + 0x1000),
        (0x710, IMAGE + 0x3001),
        (0x710, IMAGE + 0x3020),
        (0x710, IMAGE + 0x3240),
        (0x718, IMAGE + 0x2129),
        (0x718, IMAGE + 0x3008),
        (0x718, IMAGE + 0x2180 + 0x100),
        (0x718, IMAGE + 0x2018),
    ] {
        let mut b = fixture();
        set64(&mut b, at, value);
        assert!(image::import(&b).is_err(), "offset {at:x} value {value:x}");
    }
}

#[test]
fn saved_tls_data_must_be_canonical_before_invoking_the_launcher() {
    let original = image::import(&fixture()).unwrap();
    let template = original
        .windows(8)
        .position(|w| w == VALUE.to_le_bytes())
        .unwrap();
    let dir = original
        .windows(8)
        .position(|w| w == (BASE + 0x3020).to_le_bytes())
        .unwrap();
    for (offset, value) in [
        (24, 0),
        (24, 0x2101),
        (24, 0x1000),
        (24, u32::MAX),
        (28, 1),
        (dir + 32, u32::MAX),
        (dir + 40, 1),
        (template - 32, 1),
    ] {
        let mut bytes = original.clone();
        set32(&mut bytes, offset, value);
        assert!(image::prepare(&Arc::new(bytes), |_| panic!("unexpected launch")).is_err());
    }
}
