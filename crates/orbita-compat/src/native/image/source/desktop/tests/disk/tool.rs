//! Drive the actual disk-only console protocol with a range source. The
//! fixture holds no program body and cannot satisfy a whole-file load.
use super::*;
use crate::native::image::source::tool_sample as sample;
use core::sync::atomic::AtomicBool;

const PREFIX: [(usize, usize); 3] = [(0, 16), (16, 48), (64, sample::USED - 64)];
const PROBES: [usize; 5] = [64, 0x267b80, 0x8e21b0, 0x934030, 0x939000];
const META: usize = PREFIX.len() + sample::READS.len();

#[derive(Default, Copy, Clone)]
enum Fault {
    #[default]
    None,
    Short,
    Error,
    Wrapper,
    Revoke,
    Shrink,
}

#[derive(Default)]
struct Version {
    reads: AtomicUsize,
    revoked: AtomicBool,
    short: AtomicBool,
    fault: Fault,
    stop: usize,
}

impl Version {
    fn count(&self) -> usize {
        self.reads.load(Ordering::Relaxed)
    }
}

impl FileSource for Version {
    fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
        panic!("unexpected whole-file read")
    }

    fn range_len(&self) -> Option<usize> {
        Some(sample::FILE - usize::from(self.short.load(Ordering::Relaxed)))
    }

    fn range_failed(&self) -> bool {
        self.revoked.load(Ordering::Relaxed)
    }

    fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
        assert!(!self.range_failed());
        let index = self.reads.fetch_add(1, Ordering::Relaxed);
        let expected = PREFIX.iter().chain(sample::READS).nth(index)
            .copied().unwrap_or_else(|| (PROBES[index - META], 4));
        assert_eq!((at, out.len()), expected);
        out.fill(0x51);
        if self.stop == index {
            match self.fault {
                Fault::Short => return Ok(out.len() - 1),
                Fault::Error => return Err(FsError::Corrupted),
                Fault::Wrapper => out.copy_from_slice(b"\x7fELF"),
                Fault::Revoke => self.revoked.store(true, Ordering::Relaxed),
                Fault::Shrink => self.short.store(true, Ordering::Relaxed),
                Fault::None => {}
            }
        }
        Ok(out.len())
    }
}

fn read_args(i: usize) -> (u64, [u64; 6]) {
    let (at, n) = PREFIX.iter().chain(sample::READS).nth(i).copied().unwrap();
    let sequential = i < PREFIX.len();
    let nr = if sequential { 0 } else { 17 };
    (nr, [0, 0, n as u64, if sequential { 0 } else { at as u64 }, 0, 0])
}

fn request(file: &Arc<Version>, reply: &[u8]) -> Console {
    let mut c = console();
    c.bind_desktop_disk(file.clone()).unwrap();
    assert!(!c.allows_anonymous_memory());
    let mut data = Buffer([0; 5120]);
    for i in 0..META {
        let (nr, args) = read_args(i);
        assert_eq!(c.desktop_disk_read(&mut data, nr, args), Action::Resume(args[2]));
    }
    assert_eq!(file.count(), META);
    assert_eq!(c.source_extra_bytes(), 1354);
    data.0[4096..][..reply.len()].copy_from_slice(reply);
    let len = reply.len() as u64;
    assert_eq!(c.linux(&mut data, 1, [1, 4096, len, 0, 0, 0]), Action::Resume(len));
    assert_eq!(c.linux(&mut data, 60, [0; 6]), Action::Exit(0));
    c
}

#[test]
fn separate_launch_keeps_the_bound_version_exact_ranges_and_protection() {
    let file = Arc::new(Version::default());
    let other = Arc::new(Version::default());
    let mut c = request(&file, &sample::reply());
    assert!(c.bind_desktop_disk(other.clone()).is_err());
    assert!(c.bind_stdin(Arc::new(vec![])).is_err());
    let (image, used) = c.desktop_tool_launch(0).unwrap();
    assert_eq!((used, image.imports()), (sample::USED, sample::MASK));
    assert_eq!(image.entry() - image.origin(), 0x268ba0);
    assert_eq!(image.auxiliary(), (image.origin() + 64, 13));
    assert_eq!(file.count(), META + 5);
    assert_eq!(other.count(), 0);
    assert!(Arc::ptr_eq(image.source(), &(file as Arc<dyn FileSource>)));
    assert!(!Arc::ptr_eq(image.source(), &(other as Arc<dyn FileSource>)));
    #[cfg(feature = "source-desktop-extra")]
    assert!(image.supplement().is_none());
    assert_eq!(image.spans().collect::<Vec<_>>(), [
        (0, 0x268000, 1, 64, 64..0x267b60),
        (0x268000, 0x67c000, 5, 0xb80, 0x267b80..0x8e21b0),
        (0x8e4000, 0x53000, 3, 0x1b0, 0x8e21b0..0x934030),
        (0x937000, 0x8000, 3, 0x30, 0x934030..0x938fa0),
        (0x93f000, 0x2000, 3, 0, 0x939000..0x93a408),
    ]);
}

#[test]
fn same_size_and_substituted_reply_cannot_cross_launch_profiles() {
    for (bytes, reads) in [(reply(), LEGACY_READS), (split_reply(1), SPLIT_READS)] {
        let ordinary = Arc::new(Immutable::default());
        ordinary.length.store(sample::FILE - FILE, Ordering::Relaxed);
        let c = answer_reads(&ordinary, &bytes, reads);
        let prior = ordinary.bytes.load(Ordering::Relaxed);
        assert!(c.desktop_tool_launch(0).is_err());
        assert_eq!(ordinary.bytes.load(Ordering::Relaxed), prior);
        let file = Arc::new(Version::default());
        assert!(request(&file, &bytes).desktop_tool_launch(0).is_err());
        assert_eq!(file.count(), META);
    }
    for data in [sample::reply(), split_reply(1), reply()] {
        let file = Arc::new(Version::default());
        assert!(request(&file, &data).desktop_disk_launch(0).is_err());
        assert_eq!(file.count(), META);
        #[cfg(feature = "source-desktop-extra")]
        {
            let file = Arc::new(Version::default());
            assert!(request(&file, &data).desktop_disk_with_supplement(0, || panic!()).is_err());
            assert_eq!(file.count(), META);
        }
    }
}

#[test]
fn reject_bad_status_rights_entry_boundaries_and_each_import_before_any_body_probe() {
    let declined = |reply: &[u8], status| {
        let file = Arc::new(Version::default());
        assert!(request(&file, reply).desktop_tool_launch(status).is_err());
        assert_eq!(file.count(), META);
    };
    let correct = sample::reply();
    declined(&correct, 126);
    declined(&correct[..correct.len()-1], 0);
    for bit in 0..64 {
        let mut data = correct.clone();
        data[124..].copy_from_slice(&(sample::MASK ^ (1u64 << bit)).to_le_bytes());
        declined(&data, 0);
    }
    for (offset, value) in [
        (8, 0x93f000u32), (40, 7), (60, 6), (80, 5), (100, 7), (104, 0x93e000),
        (108, 0x938000), (112, u32::MAX), (116, 4096), (120, 5), (120, 7),
    ] {
        let mut data = correct.clone();
        data[offset..offset+4].copy_from_slice(&value.to_le_bytes());
        declined(&data, 0);
    }
}

#[test]
fn no_partial_metadata_is_visible_no_retry_or_rebinding_after_error() {
    for fault in [Fault::Error, Fault::Short] {
        for stop in 0..META {
            let file = Arc::new(Version { fault, stop, ..Version::default() });
            let mut c = console();
            c.bind_desktop_disk(file.clone()).unwrap();
            for i in 0..=stop {
                let mut buf = Buffer([0xa5; 5120]);
                let (nr, args) = read_args(i);
                if i < stop {
                    assert_eq!(c.desktop_disk_read(&mut buf, nr, args), Action::Resume(args[2]));
                } else {
                    for _ in 0..2 {
                        assert_eq!(c.desktop_disk_read(&mut buf, nr, args), Action::Exit(126));
                        assert_eq!(buf.0, [0xa5; 5120]);
                    }
                    assert!(c.bind_desktop_disk(Arc::new(Version::default())).is_err());
                }
            }
            assert!(c.desktop_tool_launch(0).is_err());
            assert_eq!(file.count(), stop + 1);
        }
    }
}

#[test]
fn each_probe_is_required_and_the_final_version_must_still_be_live() {
    for fault in [Fault::Short, Fault::Error, Fault::Wrapper] {
        for stop in META..META + PROBES.len() {
            let file = Arc::new(Version { fault, stop, ..Version::default() });
            assert!(request(&file, &sample::reply()).desktop_tool_launch(0).is_err());
            assert_eq!(file.count(), stop + 1);
        }
    }
    for fault in [Fault::Shrink, Fault::Revoke] {
        for stop in [META - 1, META + PROBES.len() - 1] {
            let file = Arc::new(Version { fault, stop, ..Version::default() });
            assert!(request(&file, &sample::reply()).desktop_tool_launch(0).is_err());
            assert_eq!(file.count(), stop + 1);
        }
    }
}
