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
