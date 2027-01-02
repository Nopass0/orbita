//! Drive the regular tap path against an actual deferred, signed file.
extern crate std;

use super::*;
use core::sync::atomic::{AtomicUsize, Ordering};
use orbita_fs::{FileSource, FsError};
use std::{fs::File, os::unix::fs::FileExt};

struct Input(File, AtomicUsize);
impl FileSource for Input {
    fn range_len(&self) -> Option<usize> {
        Some(125_978_938)
    }
    fn read_at(&self, offset: usize, bytes: &mut [u8]) -> Result<usize, FsError> {
        self.0
            .read_exact_at(bytes, offset as u64)
            .map_err(|_| FsError::InvalidHandle)?;
        self.1.fetch_add(bytes.len(), Ordering::Relaxed);
        Ok(bytes.len())
    }
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("review, catalog and launch must not load the APK")
    }
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn phone_stream_only_a_foreground_confirmation_installs_or_opens_a_large_apk() {
    const PATH: &str = "/home/user/Загрузки/Telegram.apk";
    let file = File::open(std::env::var_os("ORBITA_TELEGRAM_FOSS_APK").unwrap()).unwrap();
    let source = Arc::new(Input(file, AtomicUsize::new(0)));
    let reads = || source.1.load(Ordering::Relaxed);
    let mut sys = crate::system::ShellPort::demo("Phone", "Software");
    sys.fs
        .install_source(PATH, source.range_len().unwrap(), source.clone())
        .unwrap();
    let mut d = Desktop::new(Box::new(sys));
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = Android::default();
    assert!(app.route(PATH, cx.sys));
    // Loading hands the source to the metadata card. Verification
    // starts on the following poll, after the UI can display progress.
    app.poll(&mut cx);
    assert!(matches!(app.page, Page::Metadata { .. }));
    assert!(app.stream.status().is_none());
    app.event(&mut cx, Event::Confirm);
    // The demo port has neither a verification worker nor a clock. In
    // that case the card consumes one 64 KiB range per UI poll. Drive
    // exactly one full pass over this version, even on a slow source.
    assert_eq!(cx.sys.android_uptime_ms(), None);
    let pages = source.range_len().unwrap().div_ceil(64 << 10);
    for page in 0..pages {
        cx.ui.now += 0.016;
        app.poll(&mut cx);
        app.event(&mut cx, Event::Confirm);
        if let Page::Failed(error) = &app.page {
            panic!("APK review failed at page {page} of {pages}: {error:?}");
        }
        if page + 1 < pages {
            assert!(app.stream.status().is_none());
        }
    }
    assert!(
        !app.stream
            .status()
            .expect("review after the final page")
            .registered
    );
    assert!(cx.sys.android_stream_catalog().unwrap().is_empty());
    let before = reads();
    cx.ui.now += 1.;
    cx.focused = false;
    app.event(&mut cx, Event::Confirm);
    assert_eq!(reads(), before);
    cx.focused = true;
    app.event(&mut cx, Event::Confirm);
    assert!(app.stream.linking());
    app.poll(&mut cx);
    assert!(app.stream.linking());
    assert_eq!(reads(), before);
    assert!(cx.sys.android_stream_catalog().unwrap().is_empty());
    app.poll(&mut cx);
    assert!(app.stream.status().unwrap().registered);
    assert_eq!(cx.sys.android_stream_catalog().unwrap(), [PATH]);
    assert!(cx.sys.android_catalog().unwrap().is_empty());
    let indexed = reads();
    assert!(indexed > before);
    // Simulate a long synchronous scan. Neither queued input nor the
    // first frame that actually displayed Open can confirm it.
    cx.ui.now += 60.;
    app.event(&mut cx, Event::Confirm);
    app.poll(&mut cx);
    app.event(&mut cx, Event::Confirm);
    assert!(app.stream.status().unwrap().registered);
    assert_eq!(reads(), indexed);
    app.event(&mut cx, Event::Back);
    let Page::Catalog(entries) = &app.page else {
        panic!("missing package catalog")
    };
    assert_eq!(entries.iter().filter(|entry| entry.path == PATH).count(), 1);
    assert!(
        entries
            .iter()
            .any(|entry| entry.path == PATH && entry.installed)
    );
    app.event(&mut cx, Event::Select(PATH.into()));
    app.poll(&mut cx);
    assert!(app.stream.status().unwrap().registered);
    assert_eq!(reads(), indexed);
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Remove);
    assert!(app.stream.status().unwrap().deleting);
    app.event(&mut cx, Event::Confirm);
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Back);
    assert!(!app.stream.status().unwrap().deleting);
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Confirm);
    // No native process backend exists on this host. Never show an Activity.
    assert!(matches!(app.page, Page::Failed(Error::Framework)));
    assert_eq!(reads() - indexed, 65_536);
    assert!(app.route(PATH, cx.sys));
    app.poll(&mut cx);
    assert!(app.stream.status().unwrap().registered);
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Remove);
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Confirm);
    assert!(matches!(app.page, Page::Catalog(_)));
    assert!(cx.sys.android_stream_catalog().unwrap().is_empty());
    assert_eq!(cx.sys.android_snapshot(PATH).err(), Some(Error::Limit));
    assert!(cx.requests.is_empty());
}
