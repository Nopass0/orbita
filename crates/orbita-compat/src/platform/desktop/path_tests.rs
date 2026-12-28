use super::*;
use crate::native::Host;
use alloc::vec;
use core::cell::Cell;

struct Caller {
    bytes: Vec<u8>,
    reads: Cell<usize>,
}

impl Host for Caller {
    fn read(&self, ptr: u64, n: usize) -> Option<&[u8]> {
        self.reads.set(self.reads.get() + 1);
        // A speculative loan must not pull in the next page.
        let at = usize::try_from(ptr).ok()?;
        assert!((at % 4096) + n <= 4096 || (at % 4096 == 4095 && n == 2));
        self.bytes.get(at..)?.get(..n)
    }

    fn write(&mut self, _: u64, _: &[u8]) -> bool {
        panic!("path scan modified the caller")
    }
    fn nanos(&self) -> u64 {
        0
    }
    fn unix(&self) -> Option<u64> {
        None
    }
    fn random(&mut self, _: &mut [u8]) -> bool {
        false
    }
}

fn read(bytes: Vec<u8>, at: u64, wide: bool) -> (Result<String>, usize) {
    let mut host = Caller {
        bytes,
        reads: Cell::new(0),
    };
    let result = text(&Memory::stopped(&mut host), at, wide);
    (result, host.reads.get())
}

#[test]
fn ordinary_wide_and_narrow_names_need_one_checked_loan() {
    let path = "C:\\Папка\\файл.txt";
    for wide in [false, true] {
        let mut bytes: Vec<u8> = if wide {
            path.encode_utf16().flat_map(u16::to_le_bytes).collect()
        } else {
            path.as_bytes().to_vec()
        };
        bytes.resize(512, 0);
        assert_eq!(read(bytes, 0, wide), (Ok(path.into()), 1));
    }
}

#[test]
fn split_surrogates_and_unaligned_code_units_survive_chunk_boundaries() {
    for start in [0, 4096 - 256, 4093, 4095] {
        let value = alloc::format!("{}🚀", "a".repeat(127));
        let mut bytes = vec![1; start];
        bytes.extend(value.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        assert_eq!(read(bytes, start as u64, true).0, Ok(value));
    }
    let mut bytes = vec![1; 4096];
    bytes[4095] = 0;
    assert_eq!(read(bytes.clone(), 4095, false), (Ok(String::new()), 1));
    assert_eq!(read(bytes, 4095, true).0, Err(ADDRESS));
    assert_eq!(read(b"last\0".to_vec(), 0, false).0, Ok("last".into()));
    assert_eq!(read(b"last".to_vec(), 0, false).0, Err(ADDRESS));
    assert_eq!(read(vec![0; 32], u64::MAX, true).0, Err(ADDRESS));
}

#[test]
fn malformed_and_unterminated_inputs_keep_their_original_errors() {
    assert_eq!(read(vec![0xff, 0], 0, false).0, Err(1113));
    assert_eq!(read(vec![0, 0xd8, 0, 0], 0, true).0, Err(1113));
    for wide in [true, false] {
        let width = if wide { 2 } else { 1 };
        let mut bytes = vec![97; 4096 * width];
        bytes.extend_from_slice(&[0, 0]);
        assert_eq!(read(bytes.clone(), 0, wide).0, Err(206));
        bytes[4095 * width..].fill(0);
        assert_eq!(read(bytes, 0, wide).0.unwrap().chars().count(), 4095);
    }
}
