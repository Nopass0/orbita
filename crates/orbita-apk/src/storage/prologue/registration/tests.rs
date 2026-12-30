use super::*;
use crate::storage::prologue::ProbeSession;
use orbita_fs::{BlockSize, FsCapabilities, InodePermissions, VolumeId};

const APP: &[u8] = include_bytes!("../../../../tests/application/Application.apk");
const HOME: &str = "/home/user";
const SOURCE: &str = "/home/user/Загрузки/App.apk";
const REF: &str = "/home/user/Android/dev.orbita.application.ref";
const ADD: &str = "apk-prologue --install Загрузки/App.apk";
const OPEN: &str = "apk-prologue --open dev.orbita.application";
const REMOVE: &str = "apk-prologue --remove dev.orbita.application";

fn volume(blocks: u64) -> MemoryVolume {
    let block = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block,
        blocks,
        FsCapabilities {
            block_size: block,
            features: &[],
        },
    );
    fs.create_dir_all("/home/user/Загрузки").unwrap();
    fs.replace_file_path(SOURCE, APP).unwrap();
    fs
}

#[cfg(feature = "stream-launch")]
#[test]
fn native_image_reuses_only_a_live_source_version() {
    let mut fs = volume(64);
    let attach = |fs: &mut MemoryVolume| {
        prepare(fs, 1000, HOME, "apk-prologue --attach Загрузки/App.apk").unwrap()
    };
    let plan = attach(&mut fs);
    let first = plan.native_image().unwrap();
    assert!(!first.code().is_empty());
    assert!(core::ptr::eq(first, plan.native_image().unwrap()));
    fs.replace_file_path(SOURCE, APP).unwrap();
    assert_eq!(plan.native_image().err(), Some(Error::Changed));
    let fresh = attach(&mut fs);
    let second = fresh.native_image().unwrap();
    assert_eq!(first.code(), second.code());
    assert_ne!(first.code().as_ptr(), second.code().as_ptr());
}

fn no_entry(_: &Bootstrap) -> Result<(u32, String)> {
    panic!("registration or rejection must not enter code")
}

fn inspect(plan: &Bootstrap) -> Result<(u32, String)> {
    assert_eq!(plan.package, "dev.orbita.application");
    let a = plan.attach.as_ref().unwrap();
    assert_eq!(a.source.path, SOURCE);
    let file = a.file.as_ref().unwrap();
    assert!(file.registered());
    assert_eq!(file.installed_size(), Err(Error::Storage));
    file.confirm()?;
    Ok((0, "checked only".into()))
}

#[test]
fn one_registration_reopens_with_and_without_the_session_and_removes_only_the_reference() {
    let mut fs = volume(64);
    let mut first = ProbeSession::default();
    let original = fs.stat_path(SOURCE).unwrap();
    assert!(first.dispatch(&mut fs, 1000, HOME, OPEN, no_entry).is_err());
    assert!(first.dispatch(&mut fs, 1000, HOME, ADD, no_entry).is_ok());
    let saved = fs.stat_path(REF).unwrap();
    assert!(saved.size_bytes < 256 && saved.uid == 1000);
    assert_eq!(saved.permissions.0 & 0o777, 0o600);
    assert!(first.dispatch(&mut fs, 1000, HOME, ADD, no_entry).is_err());
    let revision = fs.revision();
    let mut second = ProbeSession::default();
    for (session, reuse) in [(&mut first, true), (&mut second, false)] {
        let (status, report) = session
            .dispatch(&mut fs, 1000, HOME, OPEN, inspect)
            .unwrap();
        assert_eq!(status, 0);
        assert!(report.contains(&format!("reused={reuse}")));
    }
    assert_eq!(fs.revision(), revision);
    assert!(
        first
            .dispatch(&mut fs, 1001, HOME, REMOVE, no_entry)
            .is_err()
    );
    second
        .dispatch(&mut fs, 1000, HOME, REMOVE, no_entry)
        .unwrap();
    assert!(first.dispatch(&mut fs, 1000, HOME, OPEN, no_entry).is_err());
    assert!(
        second
            .dispatch(&mut fs, 1000, HOME, OPEN, no_entry)
            .is_err()
    );
    assert_eq!(fs.stat_path(REF), Err(FsError::NotFound));
    assert_eq!(fs.stat_path(SOURCE).unwrap(), original);
    assert_eq!(fs.read_file_path(SOURCE).unwrap(), APP);
}

#[test]
fn replacement_missing_source_new_owner_and_revoked_acl_invalidate_live_registration() {
    for case in 0..9 {
        let mut fs = volume(64);
        let mut session = ProbeSession::default();
        session
            .dispatch(&mut fs, 1000, HOME, ADD, no_entry)
            .unwrap();
        match case {
            0 => fs.remove_path(SOURCE).unwrap(),
            1 => fs.replace_file_path(SOURCE, APP).unwrap(),
            2 => fs.set_owner_path(SOURCE, 1001, 1001).unwrap(),
            3 => fs.set_owner_path(REF, 1001, 1001).unwrap(),
            4 => fs
                .set_permissions_path("/home/user/Загрузки", InodePermissions(0))
                .unwrap(),
            5 => {
                let same = fs.file_version(REF).unwrap();
                fs.replace_file_path(REF, &same).unwrap();
            }
            6 => fs.create_hard_link_path(REF, "/home/user/alias").unwrap(),
            7 => fs
                .replace_file_path("/home/user/Android/dev.orbita.application.apk", APP)
                .unwrap(),
            _ => fs
                .create_hard_link_path(SOURCE, "/home/user/twin.apk")
                .unwrap(),
        }
        let rev = fs.revision();
        assert!(
            session
                .dispatch(&mut fs, 1000, HOME, OPEN, no_entry)
                .is_err()
        );
        assert_eq!(rev, fs.revision());
        if matches!(case, 0..=2 | 4 | 7 | 8) {
            session
                .dispatch(&mut fs, 1000, HOME, REMOVE, no_entry)
                .unwrap();
            assert_eq!(fs.stat_path(REF), Err(FsError::NotFound));
        }
    }
}

#[test]
fn a_registration_is_neither_authority_for_another_login_nor_a_trusted_signature() {
    let mut fs = volume(64);
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let mut session = ProbeSession::default();
    session
        .dispatch(&mut fs, 1000, HOME, ADD, no_entry)
        .unwrap();
    let saved = fs.file_version(REF).unwrap();
    fs.select_desktop_home(1002, [2; 16], false).unwrap();
    fs.create_dir_all(DIRECTORY).unwrap();
    fs.replace_file_path(REF, &saved).unwrap();
    for uid in [1000, 1002] {
        for op in [OPEN, REMOVE] {
            assert!(session.dispatch(&mut fs, uid, HOME, op, no_entry).is_err());
        }
    }
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let (_, message) = session
        .dispatch(&mut fs, 1000, HOME, OPEN, inspect)
        .unwrap();
    assert!(message.contains("reused=false"));
    for offset in [
        0,
        7,
        saved.len() - SOURCE.len() - 1,
        saved.len() - SOURCE.len() - 33,
    ] {
        let mut altered = (*saved).clone();
        altered[offset] ^= 1;
        fs.replace_file_path(REF, &altered).unwrap();
        assert!(
            ProbeSession::default()
                .dispatch(&mut fs, 1000, HOME, OPEN, no_entry)
                .is_err()
        );
    }
}

#[test]
fn no_space_does_not_create_a_receipt_or_disturb_existing_data() {
    use orbita_fs::VolumeInspector;
    let mut fs = volume(64);
    let free = fs.space_stats().free_bytes() as usize;
    fs.replace_file_path("/home/user/reserved", &alloc::vec![0;free-4096])
        .unwrap();
    // One block remains, but a new Android directory and a record need two.
    assert_eq!(fs.space_stats().free_blocks, 1);
    let mut session = ProbeSession::default();
    let rev = fs.revision();
    assert!(matches!(
        session.dispatch(&mut fs, 1000, HOME, ADD, no_entry),
        Err(SignatureError::Input(Error::Limit))
    ));
    assert_eq!(fs.revision(), rev);
    assert_eq!(fs.stat_path(DIRECTORY), Err(FsError::NotFound));
    assert_eq!(fs.read_file_path(SOURCE).unwrap(), APP);
    assert!(session.slot.is_none());
}

#[cfg(feature = "stream-launch")]
#[test]
fn a_phone_signature_is_never_transferable_to_another_path_login_or_version() {
    for case in 0..7 {
        let mut fs = volume(64);
        let mut preview = Preview::for_owner(&fs, SOURCE, APP.len()).unwrap();
        while !preview.advance() {}
        assert!(matches!(preview.signature(), Some(Signature::V2(_))));
        let mut selected = SOURCE;
        match case {
            0 => fs.remove_path(SOURCE).unwrap(),
            1 => fs.replace_file_path(SOURCE, APP).unwrap(),
            2 => fs.set_owner_path(SOURCE, 1001, 1001).unwrap(),
            3 => fs
                .set_permissions_path("/home/user/Загрузки", InodePermissions(0))
                .unwrap(),
            4 => {
                fs.select_desktop_home(1000, [0; 16], false).unwrap();
            }
            5 => preview.info.id = String::from("dev.orbita.other"),
            _ => {
                selected = "/home/user/Загрузки/Copy.apk";
                fs.create_file_path(selected, APP).unwrap();
            }
        };
        let rev = fs.revision();
        assert_eq!(
            preview.take_pages(&fs, selected).err(),
            Some(Error::Changed)
        );
        assert_eq!(fs.revision(), rev);
        assert_eq!(fs.stat_path(REF), Err(FsError::NotFound));
    }
}

#[cfg(feature = "stream-launch")]
#[test]
fn a_phone_preview_cannot_cross_the_size_boundary_or_replace_a_reference() {
    let mut fs = volume(128);
    let pkg = crate::Package::inspect(APP.to_vec()).unwrap();
    pkg.installable().unwrap();
    let mut small = preview(&fs, SOURCE).unwrap();
    while !small.advance() {}
    assert!(matches!(small.signature(), Some(Signature::V2(_))));
    assert!(
        stream::stream_review(&mut fs, SOURCE, &mut small)
            .unwrap()
            .is_none()
    );
    let mut session = ProbeSession::default();
    session
        .dispatch(&mut fs, 1000, HOME, ADD, no_entry)
        .unwrap();
    assert!(stream::stream_catalog(&mut fs).unwrap().is_empty());
    let rev = fs.revision();
    assert_eq!(install(&mut fs, &pkg), Err(Error::Changed));
    assert_eq!(
        stream::room(&fs, "dev.orbita.another", MAX_INSTALLED - 1),
        Err(Error::Limit)
    );
    assert_eq!(rev, fs.revision());
    session
        .dispatch(&mut fs, 1000, HOME, REMOVE, no_entry)
        .unwrap();
    install(&mut fs, &pkg).unwrap();
    assert!(
        session
            .dispatch(&mut fs, 1000, HOME, ADD, no_entry)
            .is_err()
    );
}

#[cfg(feature = "stream-launch")]
#[path = "receipt_tests.rs"]
mod installed;

#[cfg(feature = "stream-launch")]
#[test]
fn scan_reports_a_login_change_even_if_the_worker_already_cleared_the_watch() {
    let mut fs = volume(64);
    let mut card = Preview::for_owner(&fs, SOURCE, APP.len()).unwrap();
    let mut scan = card.take_scan().unwrap();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert!(scan.advance());
    assert_eq!(scan.restore(&mut card), Err(Error::Changed));
    assert_eq!(card.error(), Some(Error::Changed));
    assert!(card.signature().is_none() && card.file_sha256().is_none());
    assert!(card.take_pages(&fs, SOURCE).unwrap().is_none());
}

#[cfg(feature = "stream-launch")]
#[test]
fn resident_scan_belongs_only_to_the_selected_card_and_live_version() {
    let mut fs = volume(64);
    let bytes = fs.file_version(SOURCE).unwrap();
    let new = || Preview::for_owner(&fs, SOURCE, bytes.len()).unwrap();
    let mut card = new();
    let label = card.info.label.clone();
    let mut scan = card.take_scan().unwrap();
    assert!(card.take_scan().is_none());
    assert!(!card.advance());
    assert_eq!(card.info.label, label);
    assert!(card.take_pages(&fs, SOURCE).unwrap().is_none());
    while !scan.advance() {}
    assert_eq!(card.percent(), 99);
    assert!(card.file_sha256().is_none());
    assert!(card.signature().is_none());
    scan.restore(&mut card).unwrap();
    assert_eq!(card.percent(), 100);
    assert_eq!(card.info.label, label);
    assert!(matches!(card.signature(), Some(Signature::V2(_))));
    assert!(card.take_pages(&fs, SOURCE).unwrap().is_some());
    assert!(card.take_scan().is_none());

    let mut other = new();
    let other_scan = other.take_scan().unwrap();
    let mut pending = new();
    let mut job = pending.take_scan().unwrap();
    assert_eq!(other_scan.restore(&mut pending), Err(Error::Changed));
    while !job.advance() {}
    fs.replace_file_path(SOURCE, APP).unwrap();
    assert_eq!(job.restore(&mut pending), Err(Error::Changed));
    assert_eq!(pending.error(), Some(Error::Changed));
    assert!(pending.file_sha256().is_none());
    assert!(pending.signature().is_none());
}

#[cfg(feature = "stream-launch")]
#[test]
fn resident_card_pages_reuse_the_existing_allocation_and_revoke_it_on_replacement() {
    let mut fs = volume(64);
    let rev = fs.revision();
    let bytes = fs.file_version(SOURCE).unwrap();
    let mut preview = Preview::for_owner(&fs, SOURCE, bytes.len()).unwrap();
    while !preview.advance() {}
    assert!(matches!(preview.signature(), Some(Signature::V2(_))));
    let pages = preview.take_pages(&fs, SOURCE).unwrap().unwrap();
    let entry = fs.desktop_owned(SOURCE, AccessRequest::READ).unwrap();
    let source = Origin {
        uid: entry.uid,
        inode: entry.inode.0,
        path: SOURCE.into(),
        size: bytes.len(),
    };
    let input = Selection::Resident(
        fs.watch_file_version(SOURCE, &bytes)
            .unwrap()
            .open()
            .unwrap(),
    );
    let (plan, seal) =
        Bootstrap::from_review(source, pages, |at, out| input.read(at, out)).unwrap();
    assert_eq!(preview.info.id, plan.package);
    assert_eq!(preview.info.dex_files, plan.loader().unwrap().files);
    assert_eq!(preview.file_sha256().unwrap(), plan.verified.file_sha256);
    let file = ProbeFile::new(input, seal, None).unwrap();
    file.confirm().unwrap();
    assert!(!file.registered());
    assert!(Arc::ptr_eq(&bytes, &fs.file_version(SOURCE).unwrap()));
    assert_eq!(fs.revision(), rev);
    fs.replace_file_path(SOURCE, APP).unwrap();
    assert_eq!(file.check(), Err(Error::Changed));
    assert_eq!(fs.stat_path(REF), Err(FsError::NotFound));
}
