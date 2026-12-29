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
fn desktop_file_times_use_windows_epoch_and_preserve_other_fields() {
    use orbita_fs::{BlockSize, FileTimes, FsCapabilities, MemoryVolume, VolumeId};
    let mut fs = MemoryVolume::new(
        VolumeId(12),
        BlockSize(512),
        512,
        FsCapabilities { block_size: BlockSize(512), features: &[] },
    );
    fs.create_dir_all("/home/user").unwrap();
    fs.create_file_path("/home/user/clock", b"native").unwrap();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let h = view.open("/home/user/clock", AccessRequest::NONE, None, false, false, false).unwrap();
    let mut epoch = [0; 36];
    view.set_times(h, 33, Some([None, Some(0)])).unwrap();
    write_attributes(&mut epoch, &view.stat(h).unwrap(), 28);
    assert_eq!(&epoch[12..20], &[0; 8]);
    assert_eq!(&epoch[20..28], &116_444_736_000_000_000u64.to_le_bytes());
    let stamp = FileTimes::compose(1_720_001_234, 123_456_789).unwrap();
    view.set_times(h, 33, Some([Some(-1), Some(stamp)])).unwrap();
    let meta = view.stat(h).unwrap();
    for size in [28, 32] {
        let mut out = [0; 52];
        write_attributes(&mut out, &meta, size);
        assert_eq!(&out[4..12], &[0; 8]);
        assert_eq!(&out[12..20], &116_444_735_999_999_999u64.to_le_bytes());
        assert_eq!(&out[20..28], &133_644_748_341_234_567u64.to_le_bytes());
        assert_eq!(&out[size+4..size+8], &6u32.to_le_bytes());
    }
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
