use super::*;
use alloc::vec;

fn start() -> Activity {
    Package::inspect(include_bytes!("../../tests/attach/Attachment.apk").to_vec())
        .unwrap()
        .with_language("en")
        .launch()
        .unwrap()
}

#[test]
fn get_content_only_releases_the_matching_selected_media_snapshot_to_the_callback() {
    let mut app = start();
    let image = include_bytes!("../../tests/counter/alias.png");
    let movie = include_bytes!("../../../orbita-ui/src/apps/video/spiral.avi");
    assert!(app.media_result(None).is_err());
    app.click(2).unwrap();
    let request = app.media_request().unwrap();
    assert_eq!(request.mime(), "image/*");
    assert!(request.accepts("image/png"));
    assert!(!request.accepts("image/*") && !request.accepts("video/mp4"));
    assert!(app.click(3).is_err());
    app.media_result(Some(("image/png", image.to_vec())))
        .unwrap();
    assert!(app.media_request().is_none());
    assert_eq!(
        app.views()[0].text,
        format!("image/png · {} bytes", image.len())
    );
    assert_eq!(app.views()[1].text, "Prefix 137 · 80 · 78 · 71");
    app.click(3).unwrap();
    assert_eq!(app.media_request().unwrap().mime(), "video/*");
    app.media_result(Some(("video/x-msvideo", movie.to_vec())))
        .unwrap();
    assert_eq!(
        app.views()[0].text,
        format!("video/x-msvideo · {} bytes", movie.len())
    );
    assert_eq!(app.views()[1].text, "Prefix 82 · 73 · 70 · 70");
    app.click(2).unwrap();
    app.media_result(None).unwrap();
    assert_eq!(app.views()[0].text, "Selection cancelled");
    assert_eq!(app.views()[1].text, "");
}

#[test]
fn get_content_rejects_mismatches_partial_files_and_results_after_cancel() {
    let mut app = start();
    let before = app.views().to_vec();
    for (mime, body) in [
        ("image/png", b"fake".to_vec()),
        ("video/mp4", b"0000ftyp12345678".to_vec()),
        ("image/jpeg", vec![0xff, 0xd8, 0xff, 0x00]),
        ("image/jpeg", vec![0; MAX_DROP_BYTES + 1]),
        ("application/pdf", b"%PDF".to_vec()),
    ] {
        app.click(2).unwrap();
        assert!(app.media_result(Some((mime, body))).is_err());
        assert!(app.media_result(None).is_err());
        assert_eq!(app.views(), before);
    }
    app.click(2).unwrap();
    app.revoke_media();
    assert!(
        app.media_result(Some((
            "image/png",
            include_bytes!("../../tests/counter/alias.png").to_vec()
        )))
        .is_err()
    );
    assert_eq!(app.views(), before);
}

#[test]
fn picker_bitmap_factory_and_image_uri_only_display_the_confirmed_image() {
    use alloc::sync::Arc;
    let mut app = Package::inspect(include_bytes!("../../tests/preview/Preview.apk").to_vec())
        .unwrap()
        .with_language("en")
        .launch()
        .unwrap();
    let target = app.views()[3].identity();
    let input = || {
        Some((
            "image/png",
            include_bytes!("../../tests/counter/alias.png").to_vec(),
        ))
    };
    let output = || MediaBitmap::new(2, 1, Arc::new(vec![0xff712233, 0]));
    assert!(!app.wants_media_bitmap());
    app.click(1).unwrap();
    assert!(app.wants_media_bitmap());
    app.media_result_with_bitmap(input(), output()).unwrap();
    assert_eq!(app.media_view(), Some(target));
    assert_eq!(app.views()[0].text, "Selected photo");
    app.click(2).unwrap();
    assert_eq!(app.media_view(), None);
    app.media_result_with_bitmap(input(), output()).unwrap();
    assert_eq!(app.media_view(), Some(target));
    assert_eq!(app.views()[0].text, "2 × 1 · R 113");
    app.revoke_media();
    assert_eq!(app.media_view(), None);
    app.click(2).unwrap();
    app.media_result(input()).unwrap();
    assert_eq!(app.media_view(), None);
    assert_eq!(app.views()[0].text, "Cannot decode the image");
    app.click(1).unwrap();
    app.media_result(None).unwrap();
    assert_eq!(app.views()[0].text, "No selection");
    assert_eq!(app.media_view(), None);
}

#[test]
fn attachment_rejects_unsafe_names_wrong_types_oversize_and_late_results() {
    let mut app = start();
    let before = app.views().to_vec();
    for bad in [
        "",
        ".",
        "..",
        ".key",
        " note.txt",
        "x\\file.txt",
        "x/y",
        "a\0b",
        "x\u{202e}txt",
        &"z".repeat(256),
    ] {
        app.click(4).unwrap();
        assert!(
            app.media_document(bad, "text/plain", b"safe".to_vec(), None)
                .is_err()
        );
        assert!(app.media_request().is_none());
        assert_eq!(app.views(), before);
    }
    for (mime, data) in [
        ("text/plain", b"bad\0".to_vec()),
        ("text/csv", vec![0xff]),
        ("application/pdf", b"%PDF-1.6 truncated".to_vec()),
        (
            APK_MIME,
            include_bytes!("../../tests/counter/Counter.apk").to_vec(),
        ),
        ("application/zip", vec![1, 2]),
    ] {
        app.click(4).unwrap();
        assert!(app.media_document("data", mime, data, None).is_err());
        assert_eq!(app.views(), before);
    }
    app.click(4).unwrap();
    assert_eq!(
        app.media_document(
            "file.txt",
            "text/plain",
            vec![b'X'; MAX_DROP_BYTES + 1],
            None
        ),
        Err(Error::Budget)
    );
    assert!(
        app.media_document("file.txt", "text/plain", b"retry".to_vec(), None)
            .is_err()
    );
    app.click(4).unwrap();
    assert!(
        app.media_result(Some(("text/plain", b"no name".to_vec())))
            .is_err()
    );
    assert_eq!(app.views(), before);
    app.click(4).unwrap();
    app.revoke_media();
    assert!(
        app.media_document("file.txt", "text/plain", b"late".to_vec(), None)
            .is_err()
    );
    assert_eq!(app.views(), before);
}

#[test]
fn signed_attachment_reads_a_unicode_name_and_the_exact_local_limit() {
    let mut app = start();
    for (name, mime, data) in [
        ("План.md", "text/markdown", "# План\n".as_bytes().to_vec()),
        ("rows.csv", "text/csv", b"x,y\r\n1,3\r\n".to_vec()),
        ("a.pdf", "application/pdf", b"%PDF-1.7\n...\n%%EOF".to_vec()),
        ("max.txt", "text/plain", vec![b'X'; MAX_DROP_BYTES]),
    ] {
        app.click(4).unwrap();
        let length = data.len();
        let prefix = format!(
            "Prefix {} · {} · {} · {}",
            data[0], data[1], data[2], data[3]
        );
        app.media_document(name, mime, data, None).unwrap();
        assert_eq!(app.views()[0].text, format!("{mime} · {length} bytes"));
        assert_eq!(app.views()[1].text, prefix);
        assert_eq!(app.views()[5].text, name);
        assert!(!app.needs_save());
        app.click(4).unwrap();
        app.media_result(None).unwrap();
        assert!(app.views()[5].text.is_empty());
    }
}
