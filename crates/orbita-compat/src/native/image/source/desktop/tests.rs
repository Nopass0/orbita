use super::*;
#[cfg(feature = "source-desktop-disk")]
mod disk;
use crate::native::{Action, Console, Host, image};
use alloc::vec;

const USED: usize = 64 + 12 * 56;
const TABLE: usize = 0x4300;
const LABELS: usize = 0x1200;
const FILE: usize = 1 << 20;
const READER: &str = include_str!("../../../../../../../scripts/fixtures/source-command/desktop-reader.orbimg.hex");

fn reader() -> Vec<u8> {
    READER.lines().flat_map(|line| {
        (0..line.len()).step_by(2).map(move |i| u8::from_str_radix(&line[i..i + 2], 16).unwrap())
    }).collect()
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

fn reply() -> Vec<u8> {
    let mut data = Vec::from(*b"ORBRNG\x01\x01");
    for word in [
        0x304u32, 12, 3, 0x7fff04,
        0, 0, 0x1000, 0x1000, 5,
        0x1000, 0x1000, 0x3000, 0x3000, 4,
        0x5100, 0x4100, 0x1f00, 0x8000, 6,
    ] {
        data.extend_from_slice(&word.to_le_bytes());
    }
    data
}

fn console() -> Console {
    Console::new(&image::read(&reader()).unwrap(), 41, 1000, 1000)
}

fn bound(version: &Arc<Vec<u8>>) -> Console {
    let mut c = console();
    c.bind_desktop_source(version.clone()).unwrap();
    assert!(!c.allows_anonymous_memory());
    c
}

fn prefix(c: &mut Console, data: &mut Buffer) {
    for (at, len) in [(0, 16), (16, 48), (64, (USED - 64) as u64)] {
        assert_eq!(c.linux(data, 0, [0, at, len, 0, 0, 0]), Action::Resume(len));
    }
}

const LEGACY_READS: &[(usize, usize)] = &[(TABLE, 720), (0x1000, 28), (LABELS, 3293)];
const SPLIT_READS: &[(usize, usize)] = &[(TABLE, 928), (0x1000, 28), (0x1204, 1092), (0x1c00, 937)];

fn finish(version: &Arc<Vec<u8>>, response: &[u8]) -> Console {
    finish_reads(version, response, LEGACY_READS)
}

fn finish_reads(version: &Arc<Vec<u8>>, response: &[u8], reads: &[(usize, usize)]) -> Console {
    let mut c = bound(version);
    let mut data = Buffer([0; 5120]);
    prefix(&mut c, &mut data);
    assert_eq!(&data.0[..USED], &version[..USED]);
    for &(offset, len) in reads {
        let args = [0, 0, len as u64, offset as u64, 0, 0];
        assert_eq!(c.linux(&mut data, 17, args), Action::Resume(len as u64));
        assert_eq!(&data.0[..len], &version[offset..offset + len]);
    }
    data.0[4096..][..response.len()].copy_from_slice(response);
    let len = response.len() as u64;
    assert_eq!(c.linux(&mut data, 1, [1, 4096, len, 0, 0, 0]), Action::Resume(len));
    assert_eq!(c.linux(&mut data, 60, [0; 6]), Action::Exit(0));
    c
}

#[test]
fn checked_linked_main_borrows_every_span_and_preserves_original_auxiliary_records() {
    let version = Arc::new(vec![0xa5; FILE]);
    let c = finish(&version, &reply());
    assert_eq!(c.source_extra_bytes() + USED, 4777);
    c.desktop_launch(0, |main, used| {
        assert_eq!(used, USED);
        assert!(Arc::ptr_eq(&version, &main.version()));
        assert_eq!(main.imports(), 0x7fff);
        assert_eq!(main.origin(), PIE_LOAD);
        assert_eq!(main.auxiliary(), (PIE_LOAD + 64, 12));
        assert_eq!(main.regions(), SPANS);
        let p = main.program();
        assert_eq!(p.entry(), PIE_LOAD + 0x304);
        for (r, (address, prefix, range, rights)) in p.regions().iter().zip([
            (0, 64, 64..0x1000, 5),
            (0x1000, 0, 0x1000..0x4000, 1),
            (0x5000, 0x100, 0x4100..0x6000, 3),
        ]) {
            assert_eq!((r.address(), r.rights()), (PIE_LOAD + address, rights));
            assert_eq!(r.initial().0, prefix);
            assert!(core::ptr::eq(r.initial().1, &version[range]));
        }
    }).unwrap();
}

#[test]
fn desktop_reader_is_one_page_and_both_handshake_directions_fail_closed() {
    let bytes = reader();
    let p = image::read(&bytes).unwrap();
    let stack = p.stack(b"/sys/desktop-reader.orbimg\0", b"", 1000, 1000, None).unwrap();
    assert!(p.reader_address_space(&stack).is_ok());
    #[cfg(feature = "source-high-page")]
    {
        let shifted = p.into_sparse_reader().unwrap();
        let stack = shifted.stack(b"/sys/desktop-reader.orbimg\0", b"", 1000, 1000, None).unwrap();
        assert!(shifted.reader_address_space(&stack).is_ok());
    }

    let version = Arc::new(vec![0; FILE]);
    let mut ordinary = console();
    ordinary.bind_source(version.clone()).unwrap();
    let mut mem = Buffer([0; 5120]);
    for (mut c, denied) in [(ordinary, 16), (bound(&version), 64)] {
        for n in [denied, 16, 64] {
            assert_eq!(c.linux(&mut mem, 0, [0, 0, n, 0, 0, 0]), Action::Exit(126));
        }
    }
    assert!(finish(&version, &reply()).source_launch(0, |_, _| ()).is_err());
    assert!(finish(&version, &reply()).desktop_launch(126, |_, _| ()).is_err());
    assert!(Gate::desktop(FILE - 1).is_err());
    assert!(Gate::desktop(MAX_DESKTOP_FILE).is_ok());
    assert!(Gate::desktop(MAX_DESKTOP_FILE + 1).is_err());
    assert!(console().bind_source(Arc::new(vec![0; FILE + 1])).is_err());
}

#[test]
fn no_unchecked_extent_right_or_catalog_can_reach_the_linker() {
    let version = Arc::new(vec![0; FILE]);
    for (at, value) in [
        (0, 0u32), (8, 64), (8, USED as u32 - 1), (8, 0x1000), (12, 11), (16, 4),
        (20, 0x7fff03), (20, 0x800104), (20, 4), (20, 0x7ffe04),
        (24, 0x1000), (28, 0x1000), (32, 63), (36, 0x2000), (40, 4), (40, 7),
        (44, 0x2000), (48, 0x2000), (52, 0x100), (56, 0x4001), (60, 5), (60, 6),
        (64, 0x3100), (64, PIE_SPAN as u32), (68, 0x4000), (68, 0x3100), (68, 0x5100),
        (72, FILE as u32), (72, 0x220), (76, 0), (76, MAX_MAPPED as u32), (80, 7),
    ] {
        let mut bad = reply();
        bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert!(finish(&version, &bad).desktop_launch(0, |_, _| ()).is_err(), "{at} {value}");
    }
    assert!(finish(&version, &reply()[..REPLY - 1]).desktop_launch(0, |_, _| ()).is_err());
    let mut sparse = reply();
    sparse[20..24].copy_from_slice(&0x10504u32.to_le_bytes());
    assert_eq!(finish(&version, &sparse).desktop_launch(0, |main, _| main.imports()), Ok(0x105));
}

#[test]
fn positional_reads_are_disjoint_bounded_and_single_use() {
    let version = Arc::new(vec![0; FILE]);
    for (offset, len) in [(0x1000, 0), (0x1000, 3585), (0x1001, 128), (0x1000, 28),
                          (0x4200, 512), (usize::MAX, 64)] {
        let mut c = bound(&version);
        let mut data = Buffer([0; 5120]);
        prefix(&mut c, &mut data);
        for (n, at) in [(720, TABLE), (28, 0x1000)] {
            assert_eq!(c.linux(&mut data, 17, [0, 0, n, at as u64, 0, 0]), Action::Resume(n));
        }
        for (n, at) in [(len, offset), (3293, LABELS)] {
            assert_eq!(c.linux(&mut data, 17, [0, 0, n, at as u64, 0, 0]), Action::Exit(126));
        }
    }
    let mut c = bound(&version);
    let mut data = Buffer([0; 5120]);
    prefix(&mut c, &mut data);
    let len = REPLY as u64;
    data.0[..REPLY].copy_from_slice(&reply());
    assert_eq!(c.linux(&mut data, 1, [1, 0, len, 0, 0, 0]), Action::Resume(len));
    assert_eq!(c.linux(&mut data, 60, [0; 6]), Action::Exit(0));
    assert!(c.desktop_launch(0, |_, _| ()).is_err());
}

fn split_reply(mask: u64) -> Vec<u8> {
    let mut data = Vec::from(*b"ORBRNG\x01\x01");
    for word in [
        0x4020u32, 12, 4, 5,
        0, 0, 0x3000, 0x3000, 4,
        0x4000, 0x3000, 0x800, 0x800, 5,
        0x6100, 0x4100, 0x1f00, 0x1f00, 6,
        0x9000, 0x6000, 0x800, 0x3600, 6,
    ] {
        data.extend_from_slice(&word.to_le_bytes());
    }
    data.extend_from_slice(&mask.to_le_bytes());
    data
}

#[test]
fn split_read_only_metadata_and_private_writable_spans_survive_admission() {
    let version = Arc::new(vec![0xa5; FILE]);
    let c = finish_reads(&version, &split_reply(INSTALLED), SPLIT_READS);
    assert_eq!(c.source_extra_bytes() + USED, 3721);
    c.desktop_launch(0, |main, used| {
        assert_eq!(used, USED);
        assert!(Arc::ptr_eq(&version, &main.version()));
        assert_eq!(main.imports(), INSTALLED);
        assert_eq!(main.regions(), 4);
        assert_eq!(main.auxiliary(), (PIE_LOAD + 64, 12));
        let p = main.program();
        assert_eq!(p.entry(), PIE_LOAD + 0x4020);
        for (r, (start, prefix, range, rights)) in p.regions().iter().zip([
            (0, 64, 64..0x3000, 1),
            (0x4000, 0, 0x3000..0x3800, 5),
            (0x6000, 0x100, 0x4100..0x6000, 3),
            (0x9000, 0, 0x6000..0x6800, 3),
        ]) {
            assert_eq!((r.address(), r.rights()), (PIE_LOAD + start, rights));
            assert_eq!(r.initial().0, prefix);
            assert!(core::ptr::eq(r.initial().1, &version[range]));
        }
    }).unwrap();
}

#[test]
fn four_load_reply_rejects_changed_read_history_mask_entry_and_permissions() {
    let version = Arc::new(vec![0; FILE]);
    let launch = |bytes: &[u8]| {
        finish_reads(&version, bytes, SPLIT_READS).desktop_launch(0, |m, _| m.imports())
    };
    assert_eq!(launch(&reply()), Err(Error::Limit));
    assert!(finish(&version, &split_reply(1)).desktop_launch(0, |_, _| ()).is_err());
    assert!(launch(&split_reply(1)[..SPLIT_REPLY - 1]).is_err());
    assert_eq!(launch(&split_reply(0)), Err(Error::Format));
    assert_eq!(launch(&split_reply(2)), Err(Error::Format));
    for i in 0..64 {
        let mask = 1 | (1u64 << i);
        let expected = if mask & !SPLIT_CATALOG != 0 {
            Err(Error::Format)
        } else if mask & !INSTALLED != 0 {
            Err(Error::Dynamic)
        } else {
            Ok(mask)
        };
        assert_eq!(launch(&split_reply(mask)), expected);
    }
    for (at, value) in [
        (8, 0x304u32), (8, 0x4800), (8, 0x6200), (16, 3), (20, 4), (20, 0x105),
        (24, 0x1000), (28, 0x1000), (40, 5), (44, 0x2000), (48, 0x2000),
        (52, 64), (56, 0x900), (60, 4), (60, 7), (72, 0x200), (80, 7),
        (84, 0x7000), (88, 0x5000), (92, FILE as u32), (96, 0), (100, 5),
    ] {
        let mut bytes = split_reply(1);
        bytes[at..at+4].copy_from_slice(&value.to_le_bytes());
        assert!(launch(&bytes).is_err(), "{at} {value}");
    }
    let mut bytes = split_reply(1);
    for at in [32, 36] {
        bytes[at..at+4].copy_from_slice(&0x1c00u32.to_le_bytes());
    }
    assert_eq!(launch(&bytes), Err(Error::Layout)); // Names now lie beyond R.
}

#[test]
fn rows_and_names_cannot_extend_the_scratch_area_or_approach_another_table() {
    for (start, n, at, len) in [
        (0x1204, 1092, 0x1c00, 9), (0x1204, 1092, 0x1c00, 2493),
        (0x1204, 1092, 0x1647, 64), (0x1204, 1092, 0x1657, 64),
        (0x1204, 1092, 0x4200, 512), (0x1201, 1095, 0x1c00, 937),
        (0x1204, 1091, 0x1c00, 937), (0x1200, 1096, 0x1c00, 937),
    ] {
        let mut meta = Metadata::default();
        assert!(meta.record(0x1000..0x101c, TABLE));
        assert!(meta.record(start..start+n, TABLE));
        assert!(!meta.record(at..at+len, TABLE));
    }
    let mut meta = Metadata::default();
    assert!(meta.record(0x1000..0x101c, TABLE));
    assert!(meta.record(0x1204..0x1648, TABLE));
    assert!(meta.record(0x1658..0x1658+2492, TABLE));
    assert_eq!(meta.bytes(), 28+3584);
    assert!(!meta.record(0x3000..0x3100, TABLE));
}
