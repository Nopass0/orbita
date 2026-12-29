use super::*;
use core::sync::atomic::{AtomicUsize, Ordering};
use orbita_fs::{FileSource, FsError};

#[derive(Default)]
struct Immutable {
    bytes: AtomicUsize,
    short: AtomicUsize,
    corrupt: AtomicUsize,
    length: AtomicUsize,
}

impl FileSource for Immutable {
    fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
        panic!("whole-file read")
    }

    fn range_len(&self) -> Option<usize> {
        Some(FILE + self.length.load(Ordering::Relaxed))
    }

    fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
        assert!(at + out.len() <= FILE && out.len() <= 3584);
        self.bytes.fetch_add(out.len(), Ordering::Relaxed);
        out.fill((at >> 8) as u8);
        if out.len() == 4 && at == self.corrupt.load(Ordering::Relaxed) {
            out.copy_from_slice(b"\x7fELF");
        }
        Ok(out.len() - self.short.load(Ordering::Relaxed))
    }
}

fn opened(source: &Arc<Immutable>) -> Console {
    let mut c = console();
    c.bind_desktop_disk(source.clone()).unwrap();
    assert!(c.bind_stdin(Arc::new(vec![])).is_err());
    assert!(c.bind_desktop_source(Arc::new(vec![0; FILE])).is_err());
    assert!(c.bind_desktop_disk(source.clone()).is_err());
    assert!(!c.allows_anonymous_memory());
    assert!(c.desktop_disk_request(0) && c.desktop_disk_request(17));
    assert!(!c.desktop_disk_request(1) && !c.desktop_disk_request(60));
    c
}

fn answer(source: &Arc<Immutable>, response: &[u8]) -> Console {
    answer_reads(source, response, LEGACY_READS)
}

fn answer_reads(source: &Arc<Immutable>, response: &[u8], reads: &[(usize, usize)]) -> Console {
    let mut c = opened(source);
    let mut data = Buffer([0; 5120]);
    let first = [(0, 0, 16), (0, 16, 48), (0, 64, USED - 64)];
    for (nr, offset, len) in first.into_iter().chain(reads.iter().map(|&(at, n)| (17, at, n))) {
        let args = [0, 0, len as u64, if nr == 0 { 0 } else { offset as u64 }, 0, 0];
        assert_eq!(c.desktop_disk_read(&mut data, nr, args), Action::Resume(len as u64));
        assert!(data.0[..len].iter().all(|&b| b == (offset >> 8) as u8));
    }
    data.0[..response.len()].copy_from_slice(response);
    let n = response.len() as u64;
    assert_eq!(c.linux(&mut data, 1, [1, 0, n, 0, 0, 0]), Action::Resume(n));
    assert_eq!(c.linux(&mut data, 60, [0; 6]), Action::Exit(0));
    c
}

#[test]
fn range_admission_reads_only_metadata_and_three_signatures() {
    let file = Arc::new(Immutable::default());
    let c = answer(&file, &reply());
    assert_eq!(file.bytes.load(Ordering::Relaxed), 4777);
    let (image, used) = c.desktop_disk_launch(0).unwrap();
    assert_eq!(used, USED);
    assert_eq!(file.bytes.load(Ordering::Relaxed), 4789);
    assert!(Arc::ptr_eq(image.source(), &(file as Arc<dyn FileSource>)));
    assert_eq!(image.imports(), 0x7fff);
    assert_eq!(image.auxiliary(), (PIE_LOAD + 64, 12));
    assert_eq!(image.entry() - image.origin(), 0x304);
    assert_eq!(image.spans().collect::<Vec<_>>(), [
        (0, 0x1000, 5, 64, 64..0x1000),
        (0x1000, 0x3000, 1, 0, 0x1000..0x4000),
        (0x5000, 0x9000, 3, 0x100, 0x4100..0x6000),
    ]);
}

#[test]
fn failed_unwind_bad_range_or_short_transfer_is_terminal() {
    for case in 0..6 {
        let file = Arc::new(Immutable::default());
        let mut c = opened(&file);
        let mut data = Buffer([0xa5; 5120]);
        let args = [0, 0, 16, 0, 0, 0];
        let result = match case {
            0 => c.linux(&mut data, 0, args),
            1 => c.desktop_disk_read(&mut data, 17, args),
            2 => c.desktop_disk_read(&mut data, 0, [0, 0, u64::MAX, 0, 0, 0]),
            3 => c.desktop_disk_read(&mut data, 0, [1, 0, 16, 0, 0, 0]),
            4 => {
                file.length.store(1, Ordering::Relaxed);
                c.desktop_disk_read(&mut data, 0, args)
            }
            _ => {
                file.short.store(1, Ordering::Relaxed);
                c.desktop_disk_read(&mut data, 0, args)
            }
        };
        assert_eq!(result, Action::Exit(126));
        assert_eq!(c.desktop_disk_read(&mut data, 0, args), Action::Exit(126));
        assert_eq!(file.bytes.load(Ordering::Relaxed), if case == 5 { 16 } else { 0 });
        assert_eq!(data.0, [0xa5; 5120]);
        assert!(c.desktop_disk_launch(0).is_err());
    }
}

#[test]
fn bad_reply_is_rejected_before_body_reads_and_embedded_headers_stay_forbidden() {
    for at in [0, 64, 0x1000, 0x4100] {
        let file = Arc::new(Immutable::default());
        file.corrupt.store(at, Ordering::Relaxed);
        let mut response = reply();
        if at == 0 {
            response[HEADER + 2 * RECORD + 16] = 7;
        }
        assert!(answer(&file, &response).desktop_disk_launch(0).is_err());
        if at == 0 {
            assert_eq!(file.bytes.load(Ordering::Relaxed), 4777);
        }
    }
    let file = Arc::new(Immutable::default());
    let c = answer(&file, &reply());
    file.length.store(1, Ordering::Relaxed);
    assert!(c.desktop_disk_launch(0).is_err());
    assert_eq!(file.bytes.load(Ordering::Relaxed), 4777);
}

#[test]
fn split_uses_four_signatures_only_for_a_complete_system_profile() {
    for mask in [INSTALLED, SPLIT_CATALOG, u64::MAX] {
        let file = Arc::new(Immutable::default());
        let c = answer_reads(&file, &split_reply(mask), SPLIT_READS);
        assert_eq!(file.bytes.load(Ordering::Relaxed), 3721);
        let result = c.desktop_disk_launch(0);
        if mask == INSTALLED {
            let (image, used) = result.unwrap();
            assert_eq!(used, USED);
            assert_eq!(image.spans().len(), 4);
            assert_eq!(image.imports(), mask);
            assert_eq!(image.entry(), image.origin() + 0x4020);
            assert_eq!(file.bytes.load(Ordering::Relaxed), 3721 + 4*4);
        } else {
            assert!(result.is_err());
            assert_eq!(file.bytes.load(Ordering::Relaxed), 3721);
        }
    }
}
