//! Genuine aapt2 / D8 Android chooser requests and consent boundaries.
use super::*;
use alloc::{sync::Arc, vec};

const ALBUM: &[u8] = include_bytes!("../../tests/album/Album.apk");

fn album() -> Activity {
    let pkg = Package::inspect(ALBUM.to_vec())
        .unwrap()
        .with_language("en");
    assert_eq!(pkg.installable(), Ok(()));
    assert_eq!(pkg.info().id, "dev.orbita.album");
    assert!(pkg.info().permissions.is_empty());
    pkg.launch().unwrap()
}

#[test]
fn chooser_album_routes_each_tap_to_exactly_one_reviewed_request() {
    let mut app = album();
    assert_eq!(app.views()[0].text, "Preview a photo");
    let target = app.views()[4].identity();
    assert!(!app.wants_media_bitmap());
    // A plain click cannot commit an unconsumed browser handoff.
    assert!(app.click(3).is_err());
    assert!(matches!(app.click_for_handoff(3).unwrap(),
        Some(ExternalIntent::Browser(uri)) if &*uri == "https://example.org/"));
    assert!(app.media_request().is_none() && app.camera_request().is_none());
    assert!(app.click_for_handoff(1).unwrap().is_none());
    assert!(app.click_for_handoff(2).is_err());
    assert_eq!(app.media_request().unwrap().mime(), "image/*");
    assert!(app.wants_media_bitmap());
    app.media_result_with_bitmap(
        Some((
            "image/png",
            include_bytes!("../../tests/counter/alias.png").to_vec(),
        )),
        MediaBitmap::new(1, 1, Arc::new(vec![0xff001122])),
    )
    .unwrap();
    assert_eq!(app.media_view(), Some(target));
    assert_eq!(app.views()[0].text, "Selected photo");
    assert!(app.media_result(None).is_err());

    app.click(2).unwrap();
    assert_eq!(app.camera_request(), Some(CameraRequest::Capture(42)));
    assert!(app.camera_permission(true).is_err());
    assert!(app.click_for_link(3).is_err());
    let photo = CameraThumbnail::new(2, 1, vec![0xff001122, 0xff1234ab]).unwrap();
    app.camera_result(Some(photo)).unwrap();
    assert_eq!(app.views()[0].text, "Photo · 2 × 1");
    assert!(app.media_view().is_none());
    assert_eq!(app.camera_image(target).unwrap().dimensions(), (2, 1));
    assert!(app.camera_result(None).is_err());
    app.revoke_camera();
    assert!(app.camera_image(target).is_none());
}

#[test]
fn chooser_album_cancellation_revocation_and_mime_mismatch_disclose_no_image() {
    let mut app = album();
    let id = app.views()[4].identity();
    app.click(1).unwrap();
    app.media_result(None).unwrap();
    assert_eq!(app.views()[0].text, "Cancelled");
    app.click(1).unwrap();
    assert!(
        app.media_result(Some(("video/mp4", b"0000ftyp12345678".to_vec())))
            .is_err()
    );
    app.click(1).unwrap();
    app.revoke_media();
    assert!(app.media_result(None).is_err());
    app.click(2).unwrap();
    app.camera_result(None).unwrap();
    assert_eq!(app.views()[0].text, "Cancelled");
    app.click(2).unwrap();
    app.revoke_camera();
    assert!(
        app.camera_result(CameraThumbnail::new(1, 1, vec![0xff114499]))
            .is_err()
    );
    assert!(app.camera_image(id).is_none() && app.media_view().is_none());
}

#[test]
fn chooser_cannot_open_camera_when_manifest_requires_permission_and_none_was_issued() {
    let mut pkg = Package::inspect(ALBUM.to_vec()).unwrap();
    pkg.program.as_mut().unwrap().camera_declared = true;
    let mut app = pkg.launch().unwrap();
    assert!(app.click(2).is_err());
    assert!(app.camera_request().is_none());
    assert!(app.camera_result(None).is_err());
}

#[test]
fn chooser_album_one_view_shows_only_the_last_confirmed_source() {
    let mut app = album();
    let id = app.views()[4].identity();
    app.click(2).unwrap();
    app.camera_result(CameraThumbnail::new(1, 1, vec![0xff114499]))
        .unwrap();
    assert!(app.camera_image(id).is_some());

    app.click(1).unwrap();
    app.media_result_with_bitmap(
        Some((
            "image/png",
            include_bytes!("../../tests/counter/alias.png").to_vec(),
        )),
        MediaBitmap::new(1, 1, Arc::new(vec![0xff001122])),
    )
    .unwrap();
    assert_eq!(app.media_view(), Some(id));
    assert!(app.camera_image(id).is_none());
    app.click(2).unwrap();
    app.camera_result(None).unwrap();
    assert_eq!(app.views()[0].text, "Cancelled");
    assert!(app.media_view().is_none() && app.camera_image(id).is_none());
}
