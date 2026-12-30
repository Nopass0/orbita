use super::*;
use alloc::vec;

#[test]
fn native_directory_matches_the_host_builder_without_altering_payload() {
    let mut input = vec![0; BYTES];
    input[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    input[16..18].copy_from_slice(&3u16.to_le_bytes());
    input[18..20].copy_from_slice(&62u16.to_le_bytes());
    input[20..24].copy_from_slice(&1u32.to_le_bytes());
    input[32..40].copy_from_slice(&64u64.to_le_bytes());
    input[52..58].copy_from_slice(&[64, 0, 56, 0, 7, 0]);
    input[64..68].copy_from_slice(&6u32.to_le_bytes());
    for (row, block) in ROWS.iter().zip(input[120..FIRST].chunks_exact_mut(56)) {
        let &[role, protection, offset, address, file, memory, align] = row;
        let tag: u32 = match role {
            7 => 4,
            6 => 0x6474e551,
            _ => role,
        };
        let flags: u32 = match protection {
            1 => 4,
            3 => 6,
            5 => 5,
            _ => panic!(),
        };
        block[..4].copy_from_slice(&tag.to_le_bytes());
        block[4..8].copy_from_slice(&flags.to_le_bytes());
        let fields = [offset, address, address, file, memory, align];
        for (part, value) in block[8..].chunks_exact_mut(8).zip(fields) {
            part.copy_from_slice(&u64::from(value).to_le_bytes());
        }
    }
    input[FIRST..LAST].fill(0x51);
    input[LAST..].fill(0x7f);
    let mut expected = input.clone();
    crate::image::import_library(&mut expected).unwrap();
    assert_eq!(&expected[FIRST..LAST], &input[FIRST..LAST]);
    let raw = Sha256::digest(&input).into();
    let image = Sha256::digest(&expected).into();
    let mut trial = input.clone();
    trial[3_178_496] ^= 1;
    assert_eq!(native(&mut trial, raw, image), Err(IO));
    assert_eq!(trial[3_178_496], 0x50);
    assert_eq!(native(&mut input[..LAST], raw, image), Err(IO));
    assert_eq!(native(&mut input.clone(), raw, IMAGE), Err(IO));
    assert_eq!(native(&mut input, raw, image), Ok(()));
    assert!(input == expected);
}

#[cfg(feature = "source-child-proof")]
#[test]
fn map_records_are_sets_and_only_full_executable_coverage_sets_the_last_bit() {
    let mut masks = [0; 3];
    let offset = u64::from(ROWS[1][2]);
    let size = u64::from(ROWS[1][4]);
    assert_eq!(ROWS[1][1], 5);
    for (mode, length, at) in [
        (1, size, offset),
        (3, 1, offset),
        (5, size - 1, offset),
        (5, size, offset + 1),
        (5, u64::MAX, offset),
        (0, size, offset),
    ] {
        observe(&mut masks, [0, length, mode, 2, 1, at], None);
    }
    assert_eq!(masks, [15, 0, 0]);
    for (mode, error) in [(1, 5), (3, 12), (4, 13), (5, 22), (7, 1), (1, 9)] {
        observe(&mut masks, [0, size, mode, 2, 1, offset], Some(error));
    }
    assert_eq!(masks, [15, 15, 31]);
    for _ in 0..2 {
        observe(&mut masks, [0, size, 5, 2, 1, offset], None);
    }
    assert_eq!(masks, [31, 15, 31]);
}

#[cfg(feature = "source-child-proof")]
#[test]
fn read_classes_distinguish_prefixes_and_verified_regions_without_lengths() {
    for (size, expected) in [
        (0, 0), (1, 1), (16, 1), (17, 8), (64, 2), (FIRST, 8),
        (FIRST + 1, 72), (736, 68), (4095, 72), (4096, 80), (BYTES, 208),
    ] {
        assert_eq!(read_class(0, size), expected);
    }
    for (at, size, expected) in [
        (1, FIRST - 1, 32), (FIRST, 1, 96), (LAST - 1, 1, 96),
        (LAST - 1, 2, 224), (LAST, 1, 160), (BYTES - 1, 1, 160),
        (BYTES - 1, 2, 0), (BYTES, 1, 0), (usize::MAX, 1, 0), (1, usize::MAX, 0),
    ] {
        assert_eq!(read_class(at, size), expected);
    }
}
