extern crate std;

#[cfg(all(feature = "stream-launch", target_os = "linux"))]
#[path = "contract_tests.rs"]
mod contract;
#[cfg(all(
    test,
    feature = "stream-launch",
    feature = "storage",
    target_os = "linux",
    target_arch = "x86_64"
))]
#[path = "host_tests.rs"]
mod host;

use super::*;
use core::sync::atomic::AtomicUsize;
use orbita_fs::{BlockSize, FsCapabilities, VolumeId};
use std::{fs::File, os::unix::fs::FileExt};

#[cfg(feature = "stream-launch")]
type Pause = (
    std::sync::mpsc::SyncSender<()>,
    std::sync::mpsc::Receiver<()>,
);

struct Disk {
    file: File,
    len: usize,
    calls: AtomicUsize,
    bytes: AtomicUsize,
    fault: AtomicUsize,
    #[cfg(feature = "stream-launch")]
    pause: std::sync::Mutex<Option<Pause>>,
}

impl FileSource for Disk {
    fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
        panic!("must never load the whole APK")
    }
    fn range_len(&self) -> Option<usize> {
        Some(self.len)
    }
    fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
        #[cfg(feature = "stream-launch")]
        {
            let gate = self.pause.lock().unwrap().take();
            if let Some((began, resume)) = gate {
                began.send(()).map_err(|_| FsError::InvalidHandle)?;
                resume
                    .recv_timeout(std::time::Duration::from_secs(45))
                    .map_err(|_| FsError::InvalidHandle)?;
            }
        }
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

const PATH: &str = "/home/user/Загрузки/Telegram.apk";

fn empty_volume() -> MemoryVolume {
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
    fs
}

fn volume() -> (MemoryVolume, Arc<Disk>) {
    let file = File::open(std::env::var_os("ORBITA_TELEGRAM_FOSS_APK").unwrap()).unwrap();
    let len = usize::try_from(file.metadata().unwrap().len()).unwrap();
    assert_eq!(len, 125_978_938);
    let source = Arc::new(Disk {
        file,
        len,
        calls: AtomicUsize::new(0),
        bytes: AtomicUsize::new(0),
        fault: AtomicUsize::new(usize::MAX),
        #[cfg(feature = "stream-launch")]
        pause: std::sync::Mutex::new(None),
    });
    let mut fs = empty_volume();
    fs.install_source(PATH, len, source.clone()).unwrap();
    (fs, source)
}

#[cfg(all(feature = "stream-launch", target_os = "linux"))]
#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn phone_stream_native_image_reuses_verified_text_until_removal() {
    use crate::native::Image;
    use StreamAction::*;
    use std::{hint::black_box, time::Instant};

    let (mut fs, source) = volume();
    let mut preview = preview(&fs, PATH).unwrap();
    while !preview.advance() {}
    assert_eq!(preview.info.dex_files, 6);
    assert_eq!(preview.info.long_version_code(), 49279);
    let mut card = stream_review(&mut fs, PATH, &mut preview).unwrap().unwrap();
    assert_eq!(card.apply(&mut fs, Install), Ok(None));

    // Measure just the normal Open path up to the host's process boundary.
    // The receipt, source and signed directory must be checked on every hit.
    let mut open = |card: &mut StreamReview| {
        let before = source.bytes.load(Ordering::Relaxed);
        let started = Instant::now();
        let result = card.apply(&mut fs, Open);
        let ns = started.elapsed().as_nanos();
        assert_eq!(result, Err(Error::Framework));
        assert_eq!(source.bytes.load(Ordering::Relaxed) - before, 65536);
        ns
    };
    let first = open(&mut card);
    let image = card.linked_for_test().native_image().unwrap();
    let text = image.code().len();
    let retained = image.retained_bytes();
    let pointer = image.code().as_ptr();
    let mut warm = [0; 31];
    for ns in &mut warm {
        *ns = open(&mut card);
        let image = card.linked_for_test().native_image().unwrap();
        assert_eq!(image.code().as_ptr(), pointer);
    }
    warm.sort_unstable();

    // Isolate code generation from unrelated directory I/O. Keep timings
    // informational. Host scheduling must never decide a correctness test.
    let plan = card.linked_for_test();
    let mut compile = [0; 101];
    let mut lookup = [0; 101];
    for (compile_ns, lookup_ns) in compile.iter_mut().zip(&mut lookup) {
        let started = Instant::now();
        let before = black_box(Image::compile(&plan.methods).unwrap());
        *compile_ns = started.elapsed().as_nanos();
        let started = Instant::now();
        let cached = black_box(plan.native_image().unwrap());
        *lookup_ns = started.elapsed().as_nanos();
        assert_eq!(before.code(), cached.code());
    }
    compile.sort_unstable();
    lookup.sort_unstable();
    assert_eq!(card.apply(&mut fs, Remove), Ok(None));
    assert_eq!(
        card.linked_for_test().native_image().err(),
        Some(Error::Changed)
    );
    std::println!(
        "host only, no process entry: first Open {first} ns, warm Open median {} ns (31), 65536 B each, compile median {} ns and checked lookup median {} ns (101), text {text} B, retained {retained} B",
        warm[15],
        compile[50],
        lookup[50]
    );
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn verified_foss_range_reopens_the_authenticated_pages_without_installation() {
    let (mut fs, source) = volume();
    let len = source.len;
    let path = PATH;
    let rev = fs.revision();
    // The normal execution path must reject the same original before
    // touching its first page. The diagnostic does not widen this limit.
    assert_eq!(snapshot(&fs, path).err(), Some(Error::Limit));
    assert_eq!(source.calls.load(Ordering::Relaxed), 0);
    assert_eq!(fs.revision(), rev);
    std::println!("ordinary snapshot {len} B, limit {MAX_APK} B, rejected before first read");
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

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn registered_foss_install_open_reopen_and_remove_keep_one_six_dex_source() {
    const HOME: &str = "/home/user";
    const ADD: &str = "apk-prologue --install Загрузки/Telegram.apk";
    const OPEN: &str = "apk-prologue --open org.telegram.messenger.beta";
    const REMOVE: &str = "apk-prologue --remove org.telegram.messenger.beta";
    const REF: &str = "/home/user/Android/org.telegram.messenger.beta.ref";
    let (mut fs, source) = volume();
    let original = fs.stat_path(PATH).unwrap();
    let mut session = ProbeSession::default();
    let no_entry = |_: &Bootstrap| -> Result<(u32, String)> { panic!("not an open") };
    assert!(
        session
            .dispatch(&mut fs, 1001, HOME, ADD, no_entry)
            .is_err()
    );
    assert_eq!(source.calls.load(Ordering::Relaxed), 0);
    let (_, added) = session
        .dispatch(&mut fs, 1000, HOME, ADD, no_entry)
        .unwrap();
    let receipt = fs.stat_path(REF).unwrap();
    assert!(receipt.size_bytes < 256);
    assert_eq!(fs.stat_path(PATH).unwrap(), original);
    let initial = source.bytes.load(Ordering::Relaxed);
    let inspect = |plan: &Bootstrap| -> Result<(u32, String)> {
        let loader = plan.loader()?;
        assert_eq!(
            (plan.version_code, loader.files, loader.classes()),
            (49279, 6, 32710)
        );
        assert_eq!(
            loader.reads.verification_bytes + loader.reads.page_bytes,
            initial
        );
        let attachment = plan.attach.as_ref().unwrap();
        assert_eq!(attachment.source.path, PATH);
        let file = attachment.file.as_ref().unwrap();
        assert!(file.registered());
        assert_eq!(file.installed_size(), Err(Error::Storage));
        file.confirm()?;
        Ok((0, "no native entry on host".into()))
    };
    let revision = fs.revision();
    let mut bounded = 0;
    for repeat in 1..=2 {
        let before = source.bytes.load(Ordering::Relaxed);
        let (_, report) = session
            .dispatch(&mut fs, 1000, HOME, OPEN, inspect)
            .unwrap();
        assert!(report.contains("reused=true"));
        bounded = source.bytes.load(Ordering::Relaxed) - before;
        assert!((1..=3 * 65536).contains(&bounded));
        assert_eq!(
            source.bytes.load(Ordering::Relaxed),
            initial + repeat * bounded
        );
    }
    assert_eq!(fs.revision(), revision);
    fs.select_desktop_home(1002, [1; 16], false).unwrap();
    for uid in [1000, 1002] {
        assert!(
            session
                .dispatch(&mut fs, uid, HOME, OPEN, no_entry)
                .is_err()
        );
        assert!(
            session
                .dispatch(&mut fs, uid, HOME, REMOVE, no_entry)
                .is_err()
        );
    }
    let before = source.bytes.load(Ordering::Relaxed);
    assert_eq!(before, initial + 2 * bounded);
    fs.select_desktop_home(1000, [0; 16], true).unwrap();
    fs.set_owner_path(PATH, 1002, 1002).unwrap();
    assert!(
        session
            .dispatch(&mut fs, 1000, HOME, OPEN, no_entry)
            .is_err()
    );
    assert_eq!(source.bytes.load(Ordering::Relaxed), before);
    fs.set_owner_path(PATH, 1000, 1000).unwrap();
    let (_, report) = session
        .dispatch(&mut fs, 1000, HOME, OPEN, inspect)
        .unwrap();
    assert!(report.contains("reused=false"));
    assert_eq!(
        source.bytes.load(Ordering::Relaxed) - before,
        initial + bounded
    );

    // Replacing even the same backing file revokes the live views. Removal
    // must not read, rewrite or unlink the replacement.
    fs.install_source(PATH, source.len, source.clone()).unwrap();
    let replaced = fs.stat_path(PATH).unwrap();
    let reads = source.calls.load(Ordering::Relaxed);
    assert!(
        session
            .dispatch(&mut fs, 1000, HOME, OPEN, no_entry)
            .is_err()
    );
    let (_, removed) = session
        .dispatch(&mut fs, 1000, HOME, REMOVE, no_entry)
        .unwrap();
    assert!(
        session
            .dispatch(&mut fs, 1000, HOME, OPEN, no_entry)
            .is_err()
    );
    assert_eq!(reads, source.calls.load(Ordering::Relaxed));
    assert_eq!(fs.stat_path(PATH).unwrap(), replaced);
    assert_eq!(fs.stat_path(REF), Err(FsError::NotFound));
    std::println!(
        "{added}\nrecord={} B, verification/index={initial} B, two opens={bounded} B each, fresh login requires full verification, switched owner and replaced file rejected\n{removed}",
        receipt.size_bytes
    );
}

#[cfg(all(feature = "stream-launch", target_os = "linux"))]
#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn phone_stream_install_opens_original_without_a_second_v2_scan() {
    use StreamAction::*;
    const REF: &str = "/home/user/Android/org.telegram.messenger.beta.ref";
    const APP: &str = "/home/user/Android/org.telegram.messenger.beta.apk";
    let (mut fs, source) = volume();
    let reads = || source.bytes.load(Ordering::Relaxed);
    let original = fs.stat_path(PATH).unwrap();
    let inspect = |fs: &mut MemoryVolume| {
        let before = reads();
        let revision = fs.revision();
        let mut card = preview(fs, PATH).unwrap();
        assert!(stream_review(fs, PATH, &mut card).unwrap().is_none());
        while !card.advance() {
            assert!(card.percent() < 100);
        }
        assert_eq!(card.info.id, "org.telegram.messenger.beta");
        assert_eq!(card.info.long_version_code(), 49279);
        assert_eq!(card.info.dex_files, 6);
        assert_eq!(card.error(), None);
        assert!(matches!(card.signature(), Some(Signature::V2(_))));
        let hex: String = card
            .file_sha256()
            .unwrap()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(
            hex,
            "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
        );
        let checked = stream_review(fs, PATH, &mut card).unwrap().unwrap();
        assert!(stream_review(fs, PATH, &mut card).unwrap().is_none());
        assert_eq!(fs.revision(), revision);
        assert!(checked.current(PATH) && !checked.current(APP));
        let delta = reads() - before;
        assert!((source.len..=source.len + 4 * 1024 * 1024).contains(&delta));
        checked
    };
    assert_eq!(snapshot(&fs, PATH).err(), Some(Error::Limit));
    assert_eq!(reads(), 0);
    let mut checked = inspect(&mut fs);
    let verified = reads();
    let before_dex = source.calls.load(Ordering::Relaxed);
    assert!(checked.installed_reads().is_none());
    assert!(!checked.registered());
    for wrong in [Open, Remove] {
        assert_eq!(checked.apply(&mut fs, wrong), Err(Error::Changed));
    }
    assert_eq!(fs.stat_path(REF), Err(FsError::NotFound));
    assert_eq!(reads(), verified);
    assert!(checked.needs_dex());
    let before = fs.revision();
    let mut checked = std::thread::spawn(move || {
        checked.verify_dex().unwrap();
        checked
    })
    .join()
    .unwrap();
    assert!(!checked.needs_dex() && !checked.registered());
    assert_eq!(fs.stat_path(REF), Err(FsError::NotFound));
    assert_eq!(fs.revision(), before);
    let linked = reads();
    assert!(linked > verified);
    checked.verify_dex().unwrap();
    assert_eq!(checked.apply(&mut fs, Install), Ok(None));
    assert_eq!(reads(), linked);
    assert!(checked.registered());
    assert_eq!(checked.apply(&mut fs, Install), Err(Error::Changed));
    assert_eq!(fs.stat_path(APP), Err(FsError::NotFound));
    assert_eq!(fs.stat_path(PATH).unwrap(), original);
    assert_eq!(fs.stat_path(REF).unwrap().size_bytes, 160);
    assert_eq!(stream_catalog(&mut fs).unwrap(), [PATH]);
    let indexed = reads() - verified;
    // Previously 734 reads (47,963,054 bytes) on this exact APK.
    // The original directory, manifest, six DEX and a final live-page
    // check fit within 320 requests with no speculative DEX bytes.
    let calls = source.calls.load(Ordering::Relaxed) - before_dex;
    assert!((1..=320).contains(&calls));
    assert!((1..=20 * 1024 * 1024).contains(&indexed));
    let io = checked.installed_reads().unwrap();
    assert_eq!((io.pages, io.digest_bytes), (1923, 61_536));
    assert_eq!((io.page_calls, io.page_bytes), (calls, indexed));
    assert_eq!(io.selected_bytes, 19_495_101);
    // Complete pages go into the decoder's own input buffer. Digest
    // verification and the physical request counts must stay identical.
    let direct = io.direct_bytes;
    assert_eq!(direct, 291 * 65536);
    assert_eq!(io.selected_bytes - direct, 424_125);
    assert_eq!(
        (io.verification_calls, io.verification_bytes),
        (before_dex, verified)
    );
    assert!(fs.read_file_path(REF).unwrap().starts_with(b"ORBREF\x02"));
    let installed = |review: &StreamReview| {
        let before = reads();
        let plan = review.linked_for_test();
        let loader = plan.loader().unwrap();
        assert_eq!((loader.files, loader.classes()), (6, 32710));
        assert_eq!(
            loader
                .lookup("org.telegram.messenger.ApplicationLoaderImpl")
                .unwrap(),
            Some(plan.application_class().unwrap())
        );
        assert_eq!(
            crate::activity::prologue::checked_reference_paths(plan),
            Ok((
                "/data/app/org.telegram.messenger.beta/base.apk".into(),
                "/data/user/0/org.telegram.messenger.beta".into(),
            ))
        );
        assert_eq!(reads() - before, 65536);
    };
    let revision = fs.revision();
    installed(&checked);
    // A host has no Orbita process backend. The request reaches the real
    // signed directory and native compiler, then stops before CPU entry.
    for _ in 0..2 {
        let before = reads();
        assert_eq!(checked.apply(&mut fs, Open), Err(Error::Framework));
        assert!((1..=65536).contains(&(reads() - before)));
    }
    assert_eq!(fs.revision(), revision);
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert!(!checked.current(PATH));
    assert!(checked.installed_reads().is_none());
    assert_eq!(
        checked.linked_for_test().native_image().err(),
        Some(Error::Changed)
    );
    let before = reads();
    assert_eq!(checked.apply(&mut fs, Open), Err(Error::Changed));
    assert_eq!(checked.apply(&mut fs, Remove), Err(Error::Changed));
    assert_eq!(reads(), before);
    let mut fresh = inspect(&mut fs);
    assert!(fresh.registered());
    let before = reads();
    assert_eq!(fresh.apply(&mut fs, Open), Err(Error::Framework));
    assert_eq!(reads() - before, indexed + 65536);
    installed(&fresh);
    assert_eq!(fresh.apply(&mut fs, Remove), Ok(None));
    assert_eq!(fs.stat_path(PATH).unwrap(), original);
    assert_eq!(fs.stat_path(REF), Err(FsError::NotFound));
    assert!(!fresh.current(PATH));
    assert_eq!(
        crate::activity::prologue::checked_reference_paths(fresh.linked_for_test()),
        Err(Error::Changed)
    );
    assert_eq!(fresh.apply(&mut fs, Open), Err(Error::Changed));
    std::println!(
        "Phone v2 review={verified} B, 6 DEX link={indexed} B/{calls} calls, direct={direct} B, registration=160 B, retained signed source, two warm directory reads and cold reopen, no host entry"
    );
}

#[cfg(feature = "stream-launch")]
#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn phone_stream_scan_checks_every_page_once_and_restores_the_card() {
    let (mut fs, source) = volume();
    let rev = fs.revision();
    let pin = fs.file_source(PATH).unwrap();
    let baseline = Arc::strong_count(&pin);
    let mut card = preview(&fs, PATH).unwrap();
    assert_eq!(Arc::strong_count(&pin), baseline + 1);
    let before = source.bytes.load(Ordering::Relaxed);
    let calls = source.calls.load(Ordering::Relaxed);
    let mut job = card.take_scan().unwrap();
    assert!(!job.advance());
    assert_eq!(source.bytes.load(Ordering::Relaxed) - before, 65536);
    // No idle worker. Reattach, take an inline step and resume elsewhere.
    job.restore(&mut card).unwrap();
    assert!(!card.advance_page());
    let mut job = card.take_scan().unwrap();
    let thread = std::thread::spawn(move || {
        while !job.advance() {}
        job
    });
    assert!(!card.advance());
    assert!(stream_review(&mut fs, PATH, &mut card).unwrap().is_none());
    let job = thread.join().unwrap();
    assert_eq!(Arc::strong_count(&pin), baseline);
    assert_eq!(card.percent(), 99);
    assert!(card.file_sha256().is_none());
    assert!(card.signature().is_none());
    job.restore(&mut card).unwrap();
    assert_eq!(card.percent(), 100);
    assert_eq!(card.info.dex_files, 6);
    let delta = source.calls.load(Ordering::Relaxed) - calls;
    assert_eq!(delta, source.len.div_ceil(65536));
    assert_eq!(source.bytes.load(Ordering::Relaxed) - before, source.len);
    let hex: String = card
        .file_sha256()
        .unwrap()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        hex,
        "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
    );
    let review = stream_review(&mut fs, PATH, &mut card).unwrap().unwrap();
    assert!(review.current(PATH) && review.needs_dex() && !review.registered());
    assert_eq!(Arc::strong_count(&pin), baseline);
    assert_eq!(fs.revision(), rev);
    std::println!(
        "v2: {before} B lookup, {delta} pages, {} sequential bytes",
        source.len
    );
}

#[cfg(feature = "stream-launch")]
#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn phone_stream_scan_cancels_during_a_slow_read_without_fetching_the_next_page() {
    use std::{
        sync::mpsc::sync_channel,
        time::{Duration, Instant},
    };
    let (mut fs, source) = volume();
    let pin = fs.file_source(PATH).unwrap();
    let baseline = Arc::strong_count(&pin);
    let mut card = preview(&fs, PATH).unwrap();
    let calls = source.calls.load(Ordering::Relaxed);
    let bytes = source.bytes.load(Ordering::Relaxed);
    let mut job = card.take_scan().unwrap();
    let (began, wait) = sync_channel(1);
    let (resume, paused) = sync_channel(1);
    *source.pause.lock().unwrap() = Some((began, paused));
    let thread = std::thread::spawn(move || {
        assert!(job.advance());
        drop(job);
        Instant::now()
    });
    wait.recv_timeout(Duration::from_secs(45)).unwrap();
    let start = Instant::now();
    drop(card);
    let cancelled = Instant::now();
    // Only the outstanding read can retain the additional strong reference.
    assert_eq!(Arc::strong_count(&pin), baseline + 1);
    resume.send(()).unwrap();
    let stopped = thread.join().unwrap();
    assert_eq!(Arc::strong_count(&pin), baseline);
    assert_eq!(source.calls.load(Ordering::Relaxed) - calls, 1);
    assert_eq!(source.bytes.load(Ordering::Relaxed) - bytes, 65536);
    assert!(stream_catalog(&mut fs).unwrap().is_empty());
    std::println!(
        "v2: cancelled in {:?}, released by {:?} after read resumed, one 65536 B request",
        cancelled - start,
        stopped - cancelled
    );
}

#[cfg(feature = "stream-launch")]
#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn phone_stream_cancel_during_dex_read_releases_without_another_page() {
    use std::{sync::mpsc::sync_channel, time::Duration};
    let (mut fs, source) = volume();
    let mut card = preview(&fs, PATH).unwrap();
    while !card.advance() {}
    let mut review = stream_review(&mut fs, PATH, &mut card).unwrap().unwrap();
    let revision = fs.revision();
    let before = source.calls.load(Ordering::Relaxed);
    let (began, wait) = sync_channel(1);
    let (resume, paused) = sync_channel(1);
    *source.pause.lock().unwrap() = Some((began, paused));
    let ticket = Arc::new(());
    let live = Arc::downgrade(&ticket);
    let thread = std::thread::spawn(move || {
        let result = review.verify_dex_until_cancelled(|| live.strong_count() == 0);
        (review, result)
    });
    wait.recv_timeout(Duration::from_secs(45)).unwrap();
    drop(ticket);
    resume.send(()).unwrap();
    let (mut review, result) = thread.join().unwrap();
    assert_eq!(result, Err(Error::Changed));
    assert_eq!(source.calls.load(Ordering::Relaxed) - before, 1);
    assert!(!review.current(PATH));
    assert_eq!(
        review.apply(&mut fs, StreamAction::Install),
        Err(Error::Changed)
    );
    assert!(stream_catalog(&mut fs).unwrap().is_empty());
    assert_eq!(fs.revision(), revision);
}

#[cfg(feature = "stream-launch")]
#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn phone_stream_login_change_during_the_first_worker_read_revokes_publication() {
    use std::{sync::mpsc::sync_channel, time::Duration};
    let (mut fs, source) = volume();
    let mut preview = preview(&fs, PATH).unwrap();
    while !preview.advance() {}
    let mut review = stream_review(&mut fs, PATH, &mut preview).unwrap().unwrap();
    let (began, wait) = sync_channel(1);
    let (resume, paused) = sync_channel(1);
    *source.pause.lock().unwrap() = Some((began, paused));
    let thread = std::thread::spawn(move || {
        let result = review.verify_dex();
        (review, result)
    });
    wait.recv_timeout(Duration::from_secs(45)).unwrap();
    // Re-enter the same home with exactly the same path and source. Even
    // an in-flight read must fail and the old confirmation must expire.
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let rev = fs.revision();
    resume.send(()).unwrap();
    let (mut review, result) = thread.join().unwrap();
    assert!(result.is_err());
    assert!(!review.current(PATH));
    assert_eq!(
        review.apply(&mut fs, StreamAction::Install),
        Err(Error::Changed)
    );
    assert!(stream_catalog(&mut fs).unwrap().is_empty());
    assert_eq!(fs.revision(), rev);
    assert_eq!(snapshot(&fs, PATH).err(), Some(Error::Limit));
}

#[cfg(feature = "stream-launch")]
#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn phone_stream_module_plan_checks_the_logged_headers_and_the_actual_selected_pages() {
    let (mut fs, source) = volume();
    let original = fs.stat_path(PATH).unwrap();
    let revision = fs.revision();
    // Exact ZIP32 locations in this signed release. The same inode,
    // owner, file length, directory metadata and login stay in force.
    const HEADER: usize = 36_208_231;
    const DIRECTORY: usize = 125_243_716;
    const MANIFEST: usize = 16_369_021 + 49;
    const PRIMARY: usize = HEADER + 41;
    let mut card = preview(&fs, PATH).unwrap();
    source.fault.store(HEADER, Ordering::Relaxed);
    while !card.advance() {}
    assert_eq!(card.error(), Some(Error::Changed));
    assert!(card.signature().is_none() && card.file_sha256().is_none());
    assert!(stream_review(&mut fs, PATH, &mut card).unwrap().is_none());
    for at in [DIRECTORY, MANIFEST, PRIMARY, PRIMARY + 65536] {
        source.fault.store(usize::MAX, Ordering::Relaxed);
        let mut card = preview(&fs, PATH).unwrap();
        while !card.advance() {}
        let mut review = stream_review(&mut fs, PATH, &mut card).unwrap().unwrap();
        source.fault.store(at, Ordering::Relaxed);
        assert_eq!(review.verify_dex(), Err(Error::Changed), "at {at}");
        assert!(!review.current(PATH));
        assert_eq!(
            review.apply(&mut fs, StreamAction::Install),
            Err(Error::Changed)
        );
        assert!(stream_catalog(&mut fs).unwrap().is_empty());
        assert_eq!(fs.stat_path(PATH).unwrap(), original);
        assert_eq!(fs.revision(), revision);
    }
}

#[cfg(all(feature = "stream-launch", target_os = "linux"))]
#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn phone_resident_review_uses_the_original_allocation_and_releases_it_on_revocation() {
    use StreamAction::*;
    let bytes = std::fs::read(std::env::var_os("ORBITA_TELEGRAM_FOSS_APK").unwrap()).unwrap();
    assert_eq!(bytes.len(), 125_978_938);
    let allocated = bytes.as_ptr();
    let mut fs = empty_volume();
    fs.create_file_owned_exclusive(PATH, bytes).unwrap();
    let weak = {
        let current = fs.file_version(PATH).unwrap();
        assert_eq!(current.as_ptr(), allocated);
        Arc::downgrade(&current)
    };
    for installed in [false, true] {
        let mut card = preview(&fs, PATH).unwrap();
        assert!(stream_review(&mut fs, PATH, &mut card).unwrap().is_none());
        let mut scan = card.take_scan().unwrap();
        while !scan.advance() {}
        scan.restore(&mut card).unwrap();
        assert_eq!(card.info.dex_files, 6);
        assert!(matches!(card.signature(), Some(Signature::V2(_))));
        let hex: String = card
            .file_sha256()
            .unwrap()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(
            hex,
            "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
        );
        // The completed preview has no strong reference to the payload.
        assert_eq!(weak.strong_count(), 1);
        let mut review = stream_review(&mut fs, PATH, &mut card).unwrap().unwrap();
        assert_eq!(review.registered(), installed);
        assert!(review.needs_dex());
        review.verify_dex().unwrap();
        if !installed {
            assert_eq!(review.apply(&mut fs, Install), Ok(None));
        }
        // On a cold reopen the verified plan is still pending until
        // the owner confirms Open. Only then can the card report reads.
        assert_eq!(review.apply(&mut fs, Open), Err(Error::Framework));
        let reads = review.installed_reads().unwrap();
        assert_eq!((reads.pages, reads.digest_bytes), (1923, 0));
        assert_eq!((reads.verification_calls, reads.verification_bytes), (0, 0));
        assert_eq!((reads.page_calls, reads.page_bytes), (317, 20_681_332));
        assert_eq!(reads.selected_bytes, 19_495_101);
        assert_eq!(review.linked_for_test().loader().unwrap().classes(), 32710);
        assert_eq!(weak.strong_count(), 2);
        if installed {
            fs.remove_path(PATH).unwrap();
            assert!(weak.upgrade().is_none());
            assert!(!review.current(PATH));
            assert!(review.installed_reads().is_none());
            assert_eq!(review.apply(&mut fs, Open), Err(Error::Changed));
        }
        drop(review);
        assert_eq!(weak.strong_count(), usize::from(!installed));
    }
}
