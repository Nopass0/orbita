mod button;

use super::*;
use crate::{apps::browser::tests::Transport, system::DemoSystem};

const PAGE: &str = "https://docs.example/page";
fn system() -> Transport {
    Transport {
        inner: DemoSystem::boxed(),
        ticket: 0,
        polls: 0,
        cancelled: Vec::new(),
    }
}
fn response(url: &str, status: u16, content_type: &str, bytes: &[u8]) -> HttpProgress {
    HttpProgress::Complete {
        url: url.into(),
        status,
        content_type: content_type.into(),
        body: bytes.to_vec(),
        content_range: None,
        wire_length: None,
    }
}
fn job(url: &str) -> Job {
    Job {
        id: 13,
        url: url.into(),
        state: State::Failed(Problem::Cancelled),
    }
}

#[test]
fn gestures_recognise_paths_not_queries_or_fragments() {
    assert!(candidate(
        PAGE,
        "export",
        "https://docs.example/export",
        true
    ));
    assert!(!candidate(
        PAGE,
        "export",
        "https://unrelated.test/export",
        true
    ));
    assert!(!candidate(
        PAGE,
        "#read",
        "https://docs.example/guide.zip#read",
        true
    ));
    assert!(!candidate(
        PAGE,
        "/search",
        "https://docs.example/search?query=photo.zip",
        false
    ));
    assert!(candidate(
        PAGE,
        "/file",
        "https://cdn.example/path/PACKAGE.WHL?signature=abc",
        false
    ));
    let mut sys = system();
    let mut tab = Tab::new(None, &mut sys);
    tab.target(PAGE.into());
    for denied in [
        "http://cdn.example/files.zip",
        "file:///book.zip",
        "orbita:downloads",
        "/home/user/file.apk",
    ] {
        assert!(!tab.enqueue_file(denied.into(), &mut sys));
    }
    tab.session.hidden = true;
    assert!(!tab.enqueue_file("https://docs.example/archive.zip".into(), &mut sys));
    assert_eq!(sys.ticket, 0);
}

#[test]
fn archive_type_checks_prefix_redirect_partial_status_and_room() {
    let name = "https://docs.example/pkg-1.0.whl?private=1";
    let file = job(name);
    assert_eq!(file.label(), Some("pkg-1.0.whl"));
    let final_url = "https://cdn.example/opaque?token=secret";
    let zip = b"PK\x03\x04.............";
    assert_eq!(
        file.extension(final_url, "application/octet-stream", zip),
        Ok("whl")
    );
    assert_eq!(
        file.extension(final_url, "application/zip", b"<html>"),
        Err(Problem::Binary)
    );
    assert_eq!(
        file.extension("http://cdn.example/a", "application/zip", zip),
        Err(Problem::Invalid)
    );
    assert!(matches!(
        file.finish(response(final_url, 206, "application/zip", zip), zip.len()),
        Err(Problem::Status(206))
    ));
    assert!(matches!(
        file.finish(response(final_url, 404, "text/plain", b"No"), 8),
        Err(Problem::Status(404))
    ));
    assert!(matches!(
        file.finish(
            response(final_url, 200, "application/zip", zip),
            zip.len() - 1
        ),
        Err(Problem::Limit)
    ));
    let tgz = job("https://cdn.example/documentation.tar.gz");
    assert_eq!(
        tgz.extension(
            final_url,
            "application/gzip",
            &[31, 139, 8, 0, 0, 0, 0, 0, 0, 3]
        ),
        Ok("tar.gz")
    );
    assert_eq!(
        tgz.extension(final_url, "application/gzip", zip),
        Err(Problem::Binary)
    );
    assert_eq!(
        job("https://cdn.example/e.apk").extension(
            final_url,
            "application/vnd.android.package-archive",
            zip
        ),
        Err(Problem::Binary)
    );
}

#[test]
fn queue_cancel_retry_and_duplicates_keep_the_page_alive() {
    let mut sys = system();
    let mut tab = Tab::new(None, &mut sys);
    tab.target(PAGE.into());
    tab.scroll = 93.;
    let url = "https://cdn.example/payload.zip";
    assert!(tab.enqueue_file(url.into(), &mut sys));
    assert!(tab.enqueue_file(alloc::format!("{url}#track"), &mut sys));
    assert_eq!(sys.ticket, 1);
    assert!(tab.files.poll(&mut sys));
    assert_eq!(tab.files.active().collect::<Vec<_>>(), [(1, 5, None)]);
    assert!(tab.files.cancel(1, &mut sys));
    assert!(!tab.files.cancel(1, &mut sys));
    assert_eq!(sys.cancelled, [1]);
    tab.retry_file(0, &mut sys);
    assert_eq!(sys.ticket, 2);
    assert!(tab.files.poll(&mut sys));
    assert!(tab.files.poll(&mut sys));
    assert!(!tab.files.poll(&mut sys));
    assert!(matches!(
        tab.files.jobs[0].state,
        State::Failed(Problem::Binary)
    ));
    assert!(tab.save_file(0, &mut sys).is_none());
    assert_eq!(tab.url(), PAGE);
    assert!(tab.problem.is_none());
    assert_eq!(tab.scroll, 93.);
    for i in 1..=MAX_JOBS {
        tab.enqueue_file(
            alloc::format!("https://cdn.example/archive-{i}.zip"),
            &mut sys,
        );
    }
    assert_eq!(tab.files.jobs.len(), MAX_JOBS);
    assert!(tab.files.full);
    tab.files.release(&mut sys);
    assert_eq!(sys.cancelled, [1, 3, 4]);
}

#[cfg(feature = "system")]
#[test]
fn only_a_save_persists_bytes_and_the_private_list_never_leaks() {
    let mut sys = system();
    let mut tab = Tab::new(None, &mut sys);
    tab.target(PAGE.into());
    tab.private = true;
    let file = job("https://cdn.example/book.zip?client=opaque");
    let body = b"PK\x05\x06..................";
    let state = file
        .finish(
            response("https://cdn.example/file", 200, "application/zip", body),
            MAX_READY,
        )
        .unwrap();
    tab.files.jobs.push(Job { state, ..file });
    assert!(tab.downloads.is_empty());
    let path = tab.save_file(0, &mut sys).unwrap().unwrap();
    assert_eq!(path, "/home/user/Загрузки/book.zip");
    assert_eq!(sys.read_file(&path).unwrap(), body);
    assert_eq!(tab.downloads, [path]);
    assert!(Tab::new(None, &mut sys).downloads.is_empty());
    assert!(tab.files.empty());
    assert!(tab.save_file(0, &mut sys).is_none());
}

#[test]
fn apk_download_handoff_only_enters_a_fresh_public_downloads_page() {
    let mut sys = system();
    let raw = "https://example.org/Example.apk?release=1";
    let accepted = || Address::parse(raw).unwrap();
    let mut tab = Tab::new(None, &mut sys);
    assert!(!tab.enqueue_apk(accepted(), &mut sys));
    tab.navigate(Panel::Downloads.address(), &mut sys);
    for raw in [
        "http://example.org/a.apk",
        "https://example.org/a.zip",
        "https://example.org/search?pkg=a.apk",
        "https://example.org/.apk",
    ] {
        assert!(!tab.enqueue_apk(Address::parse(raw).unwrap(), &mut sys));
    }
    tab.private = true;
    assert!(!tab.enqueue_apk(accepted(), &mut sys));
    tab.private = false;
    tab.session.hidden = true;
    assert!(!tab.enqueue_apk(accepted(), &mut sys));
    tab.session.hidden = false;
    tab.files.next = u64::MAX;
    assert!(!tab.enqueue_apk(accepted(), &mut sys));
    tab.files.next = 0;
    assert_eq!(sys.ticket, 0);
    assert!(tab.enqueue_apk(accepted(), &mut sys));
    assert!(!tab.enqueue_apk(accepted(), &mut sys));
    assert_eq!(sys.ticket, 1);
    assert_eq!(tab.files.jobs[0].url, raw);
    assert!(tab.files.cancel(1, &mut sys));
    assert_eq!(sys.cancelled, [1]);
    assert!(tab.save_file(0, &mut sys).is_none());
}

#[cfg(feature = "system")]
#[test]
fn apk_download_requires_secure_final_url_valid_archive_and_separate_save() {
    let mut sys = system();
    let mut tab = Tab::new(Some(Panel::Downloads.address()), &mut sys);
    let raw = "https://example.org/Example.apk";
    let final_url = "https://cdn.example.org/release";
    let mime = "application/octet-stream";
    let bytes = include_bytes!("../../../../../../orbita-apk/tests/fetch/Fetch.apk");
    let file = job(raw);
    for bad in [
        response("http://cdn.example.org/release", 200, mime, bytes),
        response("file:///release", 200, mime, bytes),
        response(final_url, 206, mime, bytes),
        response(final_url, 200, mime, &bytes[..bytes.len() - 1]),
        response(final_url, 200, mime, b"PK\x03\x04invalid"),
        response(final_url, 200, "text/html", bytes),
        response(final_url, 403, mime, bytes),
    ] {
        assert!(file.finish(bad, MAX_READY).is_err());
    }
    for ty in [mime, "application/vnd.android.package-archive"] {
        assert!(matches!(
            file.finish(response(final_url, 200, ty, bytes), MAX_READY),
            Ok(State::Ready { ext: "apk", .. })
        ));
    }
    let state = file
        .finish(response(final_url, 200, mime, bytes), MAX_READY)
        .unwrap();
    tab.files.jobs.push(Job { state, ..file });
    assert!(tab.downloads.is_empty());
    let expected = "/home/user/Загрузки/Orbita-1.apk";
    assert!(sys.read_file(expected).is_err());
    let path = tab.save_file(0, &mut sys).unwrap().unwrap();
    assert_eq!(path, expected);
    assert_eq!(sys.read_file(&path).unwrap(), *bytes);
    assert!(sys.inner.android_catalog().unwrap().is_empty());
    assert!(tab.files.empty());
}
