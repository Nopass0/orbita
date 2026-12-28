use super::*;
use crate::runtime::file_command_tests::{sample_directory, volume};
use core::sync::atomic::{AtomicUsize, Ordering};

struct File {
    data: Arc<Vec<u8>>,
    read: AtomicUsize,
    fault: bool,
}

impl File {
    fn install(fs: &mut MemoryVolume, file: Vec<u8>, fault: bool) -> Arc<Self> {
        let source = Arc::new(Self {
            data: Arc::new(file),
            read: AtomicUsize::new(0),
            fault,
        });
        fs.install_source("/work/image", source.data.len(), source.clone()).unwrap();
        source
    }
}

struct Cursor(Arc<File>, usize);

impl FileSource for File {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("synchronous read on a desktop delivery");
    }

    fn begin(self: Arc<Self>) -> Result<Option<Box<dyn FileRead>>, FsError> {
        Ok(Some(Box::new(Cursor(self, 0))))
    }
}

impl FileRead for Cursor {
    fn step(&mut self, limit: usize) -> Result<Option<Arc<Vec<u8>>>, FsError> {
        if self.0.fault {
            return Err(FsError::Corrupted);
        }
        let n = limit.min(self.0.data.len() - self.1);
        self.0.read.fetch_add(n, Ordering::Relaxed);
        self.1 += n;
        Ok((self.1 == self.0.data.len()).then(|| self.0.data.clone()))
    }
}

#[test]
fn initial_submission_does_no_io_and_yields_without_losing_the_version() {
    let mut fs = volume();
    let original = File::install(&mut fs, sample_directory(), false);
    let selected = WindowSource::select(&fs, "/work/image", Some("sample")).unwrap();
    let mut read = selected.begin().unwrap().unwrap();
    assert_eq!(original.read.load(Ordering::Relaxed), 0);
    assert_eq!(read.step(51), Ok(None));
    let second = File::install(&mut fs, b"replacement".to_vec(), false);
    fs.remove_path("/work/image").unwrap();
    assert_eq!(read.step(19), Ok(None));
    assert_eq!(original.read.load(Ordering::Relaxed), 70);
    let data = read.step(512).unwrap().unwrap();
    assert_eq!(second.read.load(Ordering::Relaxed), 0);
    assert!(Arc::ptr_eq(&data, &original.data));
    assert_eq!(read.step(1), Err(READ));
}

#[test]
fn final_validation_rejects_name_mismatch_reserved_program_and_truncation() {
    let mut fs = volume();
    let good = sample_directory();
    let mut reserved = good.clone();
    let at = reserved.windows(6).position(|w| w == b"sample").unwrap();
    reserved.splice(at..at + 6, b"TeLeGrAm".iter().copied());
    reserved[at-8..at-4].copy_from_slice(&8u32.to_le_bytes());
    let size = reserved.len() as u32;
    reserved[8..12].copy_from_slice(&size.to_le_bytes());
    for (file, expected, msg) in [
        (good.clone(), Some("other"), NAME),
        (reserved, None, NAME),
        (good[..good.len()-1].to_vec(), None, IMAGE),
        (b"plain text".to_vec(), None, IMAGE),
    ] {
        File::install(&mut fs, file, false);
        let selected = WindowSource::select(&fs, "/work/image", expected).unwrap();
        assert_eq!(selected.begin().unwrap().unwrap().step(512), Err(msg));
    }
    File::install(&mut fs, good, false);
    let explicit = WindowSource::select(&fs, "/work/image", None).unwrap();
    assert!(explicit.begin().unwrap().unwrap().step(512).unwrap().is_some());
}

#[test]
fn failed_medium_and_symlinks_never_fall_back_to_another_source() {
    let mut fs = volume();
    File::install(&mut fs, sample_directory(), true);
    fs.create_symlink_path("/work/jump", "/work/image").unwrap();
    assert!(WindowSource::select(&fs, "/work/jump", None).is_err());
    let file = WindowSource::select(&fs, "/work/image", None).unwrap();
    assert_eq!(file.begin().unwrap().unwrap().step(512), Err(READ));
}

#[test]
fn transfer_budget_reacts_to_cost_and_remains_sector_aligned() {
    let mut bytes = INITIAL;
    for t in [0, 2500, 4300, 6000] {
        assert_eq!(adjust(bytes, t), INITIAL);
    }
    for _ in 0..12 {
        bytes = adjust(bytes, 2499);
        assert!(bytes.is_power_of_two() && bytes <= WindowRead::MAX_TURN_BYTES);
    }
    assert_eq!(bytes, 2 * 1024 * 1024);
    assert_eq!(adjust(bytes, 6001), bytes / 2);
    assert_eq!(adjust(bytes, 12000), bytes / 2);
    assert_eq!(adjust(bytes, 12001), bytes / 4);
    for _ in 0..12 {
        bytes = adjust(bytes, u64::MAX);
        assert!(bytes.is_power_of_two() && bytes >= MIN);
    }
    assert_eq!(bytes, 32 * 1024);
    assert_eq!(adjust(bytes, 1), 2 * MIN);
}

#[test]
fn clock_regression_does_not_speed_up_a_turn_or_cross_file_identity() {
    let mut fs = volume();
    let file = File::install(&mut fs, sample_directory(), false);
    let selected = WindowSource::select(&fs, "/work/image", Some("sample")).unwrap();
    let mut read = selected.begin().unwrap().unwrap();
    let mut clock = [100, 99].into_iter();
    let turn = read.turn(|| clock.next().unwrap()).unwrap();
    assert_eq!((turn.budget, turn.elapsed_us, read.budget), (INITIAL, 0, INITIAL));
    assert!(Arc::ptr_eq(&turn.complete.unwrap(), &file.data));
    let mut next = selected.begin().unwrap().unwrap();
    let mut clock = [0, 24_000].into_iter();
    let turn = next.turn(|| clock.next().unwrap()).unwrap();
    assert_eq!((turn.budget, turn.elapsed_us, next.budget), (INITIAL, 24_000, MIN));
    assert_eq!(read.budget, INITIAL);
}
