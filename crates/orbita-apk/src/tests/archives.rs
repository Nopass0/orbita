use super::*;

const ARCHIVE: &[u8] = include_bytes!("../../tests/archive/Archive.apk");

fn start() -> Activity {
    let mut app = Package::inspect(ARCHIVE.to_vec())
        .unwrap()
        .launch()
        .unwrap();
    assert!(!app.retains_archive());
    assert_eq!(app.click_for_handoff(3), Ok(None));
    assert_eq!(app.click_for_handoff(2), Ok(None));
    assert_eq!(app.media_request().unwrap().mime(), APK_MIME);
    app
}

#[test]
fn signed_selection_exposes_metadata_once_then_requires_a_distinct_review_tap() {
    let mut app = start();
    let file = Package::inspect(COUNTER.to_vec()).unwrap();
    app.archive_result(&file).unwrap();
    assert!(app.retains_archive());
    assert_eq!(app.views()[0].text, "dev.orbita.counter");
    assert_eq!(app.views()[1].text, "1.0");
    assert_eq!(app.archive_result(&file), Err(Error::State));
    assert_eq!(app.click_for_link(3), Err(Error::State));
    assert_eq!(app.click(3), Err(Error::State));
    assert_eq!(
        app.click_for_handoff(3),
        Ok(Some(ExternalIntent::ReviewArchive))
    );
    assert!(!app.retains_archive());
    assert_eq!(app.click_for_handoff(3), Ok(None));
}

#[test]
fn cancelled_repeated_and_backgrounded_pickers_leave_no_review_capability() {
    let mut app = start();
    let file = Package::inspect(COUNTER.to_vec()).unwrap();
    app.media_result(None).unwrap();
    assert_eq!(app.views()[0].text, "Selection cancelled");
    assert!(!app.retains_archive());
    app.click(2).unwrap();
    app.archive_result(&file).unwrap();
    app.click(2).unwrap();
    assert!(!app.retains_archive());
    app.media_result(None).unwrap();
    assert_eq!(app.click_for_handoff(3), Ok(None));
    app.click(2).unwrap();
    app.archive_result(&file).unwrap();
    app.revoke_media();
    assert_eq!(app.click_for_handoff(3), Ok(None));
}

#[test]
fn media_api_refuses_apk_bytes_and_archives_cannot_review_themselves() {
    let mut app = start();
    assert_eq!(
        app.archive_result(&Package::inspect(ARCHIVE.to_vec()).unwrap()),
        Err(Error::State)
    );
    for mime in [
        APK_MIME,
        "image/png",
        "application/octet-stream",
        "application/zip",
        "video/mp4",
    ] {
        app.click(2).unwrap();
        assert_eq!(
            app.media_result(Some((mime, COUNTER.to_vec()))),
            Err(Error::State)
        );
        assert!(!app.retains_archive());
    }
    let mut app = Package::inspect(include_bytes!("../../tests/attach/Attachment.apk").to_vec())
        .unwrap()
        .launch()
        .unwrap();
    app.click(2).unwrap();
    assert_eq!(
        app.archive_result(&Package::inspect(COUNTER.to_vec()).unwrap()),
        Err(Error::State)
    );
    assert!(!app.retains_archive());
}

#[test]
fn only_a_verified_compatible_package_is_delivered() {
    assert!(Package::inspect(COUNTER[..COUNTER.len() - 1].to_vec()).is_err());
    let mut pkg = Package::inspect(COUNTER.to_vec()).unwrap();
    let mut app = start();
    for (signature, reason) in [
        (Signature::Invalid, Error::SignerInvalid),
        (Signature::NoV2, Error::SignerUnsupported),
        (Signature::RsaSize(1024), Error::SignerUnsupported),
    ] {
        pkg.signature = signature;
        assert_eq!(app.archive_result(&pkg), Err(reason));
        assert!(!app.retains_archive());
        app.click(2).unwrap();
    }
    pkg.program = Err(Error::Framework);
    assert_eq!(app.archive_result(&pkg), Err(Error::Framework));
    assert!(!app.retains_archive());
}

const COURIER: &[u8] = include_bytes!("../../tests/courier/Courier.apk");

fn courier() -> Activity {
    let package = Package::inspect(COURIER.to_vec()).unwrap();
    package.installable().unwrap();
    let mut app = package.launch().unwrap();
    assert_eq!(app.click_for_handoff(3), Ok(None));
    assert_eq!(app.click_for_handoff(4), Ok(None));
    assert_eq!(app.click_for_handoff(2), Ok(None));
    assert_eq!(app.media_request().unwrap().mime(), APK_MIME);
    app
}

#[test]
fn signed_courier_stages_exact_selected_bytes_for_one_native_review() {
    let mut app = courier();
    let file = Package::inspect(COUNTER.to_vec()).unwrap();
    assert!(COUNTER.len() > 4096 && COUNTER.len() % 4096 != 0);
    app.archive_result(&file).unwrap();
    assert!(app.retains_archive());
    assert_eq!(app.views()[0].text, "dev.orbita.counter");
    assert_eq!(app.views()[1].text, "Ready for review");
    assert_eq!(app.archive_result(&file), Err(Error::State));
    assert_eq!(app.click_for_link(3), Err(Error::State));
    assert_eq!(app.click(3), Err(Error::State));
    assert!(app.retains_archive());
    assert_eq!(
        app.click_for_handoff(3),
        Ok(Some(ExternalIntent::ReviewArchive))
    );
    assert!(!app.retains_archive());
    assert_eq!(app.click_for_handoff(3), Ok(None));
}

#[test]
fn signed_courier_discard_cancel_and_revoke_expire_the_ticket() {
    let mut app = courier();
    let file = Package::inspect(COUNTER.to_vec()).unwrap();
    app.media_result(None).unwrap();
    assert_eq!(app.views()[0].text, "Selection cancelled");
    assert!(!app.retains_archive());
    app.click(2).unwrap();
    app.archive_result(&file).unwrap();
    assert_eq!(app.click_for_handoff(4), Ok(None));
    assert_eq!(app.views()[0].text, "Session discarded");
    assert!(!app.retains_archive());
    assert_eq!(app.click_for_handoff(3), Ok(None));
    app.click(2).unwrap();
    app.archive_result(&file).unwrap();
    assert!(app.retains_archive());
    app.click(2).unwrap();
    assert!(!app.retains_archive());
    app.media_result(None).unwrap();
    assert_eq!(app.click_for_handoff(3), Ok(None));
    app.click(2).unwrap();
    app.archive_result(&file).unwrap();
    app.revoke_media();
    assert!(!app.retains_archive());
    assert!(app.click_for_handoff(3).is_err());
}
