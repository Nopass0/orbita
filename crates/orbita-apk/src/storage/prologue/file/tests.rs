extern crate std;

use super::*;
use core::sync::atomic::AtomicUsize;
use orbita_fs::{BlockSize, FsCapabilities, VolumeId};
use std::{fs::File, os::unix::fs::FileExt};

struct Disk {
    file: File,
    len: usize,
    calls: AtomicUsize,
    bytes: AtomicUsize,
    fault: AtomicUsize,
}

impl FileSource for Disk {
    fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
        panic!("must never load the whole APK")
    }
    fn range_len(&self) -> Option<usize> {
        Some(self.len)
    }
    fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
        self.file
            .read_exact_at(out, at as u64)
            .map_err(|_| FsError::InvalidHandle)?;
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(out.len(), Ordering::Relaxed);
        if let Some(b) = out.get_mut(self.fault.load(Ordering::Relaxed).wrapping_sub(at)) {
            *b ^= 1;
        }
        Ok(out.len())
    }
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn verified_foss_range_reopens_the_authenticated_pages_without_installation() {
    let file = File::open(std::env::var_os("ORBITA_TELEGRAM_FOSS_APK").unwrap()).unwrap();
    let len = usize::try_from(file.metadata().unwrap().len()).unwrap();
    assert_eq!(len, 125_978_938);
    let source = Arc::new(Disk {
        file,
        len,
        calls: AtomicUsize::new(0),
        bytes: AtomicUsize::new(0),
        fault: AtomicUsize::new(usize::MAX),
    });
    let block = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block,
        65536,
        FsCapabilities {
            block_size: block,
            features: &[],
        },
    );
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    fs.create_dir_all("/home/user/Загрузки").unwrap();
    let path = "/home/user/Загрузки/Telegram.apk";
    fs.install_source(path, len, source.clone()).unwrap();
    let rev = fs.revision();
    let command = "apk-prologue --attach Загрузки/Telegram.apk";
    assert!(prepare(&mut fs, 1001, "/home/user", command).is_err());
    assert_eq!(source.calls.load(Ordering::Relaxed), 0);
    let plan = prepare(&mut fs, 1000, "/home/user", command).unwrap();
    assert_eq!(plan.package, "org.telegram.messenger.beta");
    let loader = plan.loader().unwrap();
    assert_eq!((loader.files, loader.classes()), (6, 32710));
    let hex = |bytes: [u8; 32]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    assert_eq!(
        hex(plan.verified.file_sha256),
        "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
    );
    assert_eq!(
        hex(plan.verified.certificate_sha256),
        "fb5b1608985fc70c1fc8ab24cf632701f770460c720bc18e3502ddff3065bd44"
    );
    let a = plan.attach.as_ref().unwrap();
    assert_eq!(a.source.path, path);
    assert_eq!(a.source.uid, 1000);
    assert_eq!(a.source.inode, fs.stat_path(path).unwrap().inode.0);
    let view = a.file.as_ref().unwrap();
    assert_eq!(view.installed_size(), Err(Error::Storage));
    assert_eq!(view.confirm_directory(), Err(Error::Storage));
    let reads = &loader.reads;
    let initial = reads.verification_bytes + reads.page_bytes;
    assert_eq!(source.bytes.load(Ordering::Relaxed), initial);
    assert_eq!(
        source.calls.load(Ordering::Relaxed),
        reads.verification_calls + reads.page_calls
    );
    view.confirm().unwrap();
    let trailer = source.bytes.load(Ordering::Relaxed) - initial;
    const PAGE: usize = 65536;
    assert_eq!(trailer, len % PAGE);
    let mut expected = [0; 31];
    source
        .file
        .read_exact_at(&mut expected, (PAGE - 9) as u64)
        .unwrap();
    let mut out = [0; 31];
    view.read_exact_at(PAGE - 9, &mut out).unwrap();
    assert_eq!(out, expected);
    assert_eq!(
        source.bytes.load(Ordering::Relaxed) - initial - trailer,
        2 * PAGE
    );

    // Corruption outside the requested span, but in its second signed
    // page, must also discard the valid prefix copied from the first.
    source.fault.store(PAGE + 900, Ordering::Relaxed);
    assert_eq!(view.read_exact_at(PAGE - 9, &mut out), Err(Error::Changed));
    assert_eq!(out, [0; 31]);
    source.fault.store(usize::MAX, Ordering::Relaxed);
    let calls = source.calls.load(Ordering::Relaxed);
    assert_eq!(view.confirm(), Err(Error::Changed));
    assert_eq!(calls, source.calls.load(Ordering::Relaxed));
    assert_eq!(rev, fs.revision());
    std::println!(
        "{} {len} bytes, 6 DEX, 32710 classes, {reads:?}; ZIP end reread {trailer} B, 31 B across two pages in 131072 B, tamper rejected, no installation or entry",
        plan.package
    );
}
