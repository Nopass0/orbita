use super::*;
use orbita_fs::{BlockSize, FileSource, FsCapabilities, VolumeId};

const APP: &[u8] = include_bytes!("../../../../tests/links/Links.apk");
const PATH: &str = "/home/user/Загрузки/Links.apk";

fn volume() -> MemoryVolume {
    let block = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block,
        64,
        FsCapabilities {
            block_size: block,
            features: &[],
        },
    );
    fs.create_dir_all("/home/user/Загрузки").unwrap();
    fs.replace_file_path(PATH, APP).unwrap();
    fs
}

fn review(fs: &MemoryVolume) -> (Preview, PreviewContent, PreviewDigest) {
    let mut card = Preview::for_owner(fs, PATH, APP.len()).unwrap();
    let (content, digest) = card.take_scan().unwrap().split().ok().unwrap();
    (card, content, digest)
}

#[test]
fn a_full_queue_can_return_either_half_at_its_current_offset() {
    let fs = volume();
    let original = Arc::downgrade(&fs.file_version(PATH).unwrap());
    let baseline = original.strong_count();
    for file_first in [false, true] {
        for turns in 0..=4 {
            let (mut card, mut content, mut digest) = review(&fs);
            assert_eq!(original.strong_count(), baseline + 1);
            if file_first {
                assert!(digest.advance());
                assert_eq!(card.percent(), 99);
            }
            for step in 1..=turns {
                assert_eq!(content.advance(), step == 4);
            }
            assert!(card.signature().is_none() && card.file_sha256().is_none());
            assert!(card.take_pages(&fs, PATH).unwrap().is_none());
            let mut job = content.join(digest).unwrap();
            if file_first {
                job = job.split().err().expect("cannot split a resumed digest");
            }
            let mut pending = 0;
            while !job.advance() {
                pending += 1;
                assert!(pending < 4);
            }
            assert_eq!(pending, 4usize.saturating_sub(turns + 1));
            job.restore(&mut card).unwrap();
            assert_eq!(card.percent(), 100);
            assert!(matches!(card.signature(), Some(Signature::V2(_))));
            assert_eq!(card.file_sha256(), Some(Sha256::digest(APP).into()));
            assert!(card.take_pages(&fs, PATH).unwrap().is_some());
            assert_eq!(original.strong_count(), baseline);
        }
    }
}

#[test]
fn identical_live_snapshots_do_not_authorize_cross_card_results() {
    let fs = volume();
    let (_one, first, file_one) = review(&fs);
    let (_two, second, file_two) = review(&fs);
    assert_eq!(first.join(file_two).err(), Some(Error::Changed));
    assert_eq!(second.join(file_one).err(), Some(Error::Changed));
}

#[test]
fn rejoining_checks_replacement_logout_removal_and_owner_changes() {
    for event in 0..4 {
        let mut fs = volume();
        let (mut card, mut content, mut digest) = review(&fs);
        assert!(!content.advance());
        if event == 0 {
            assert!(digest.advance());
            while !content.advance() {}
        }
        match event {
            0 => fs.replace_file_path(PATH, APP).unwrap(),
            1 => fs.select_desktop_home(1000, [0; 16], false).unwrap(),
            2 => fs.remove_path(PATH).unwrap(),
            _ => fs.set_owner_path(PATH, 1234, 1234).unwrap(),
        };
        assert!(content.advance() && digest.advance());
        let job = content.join(digest).unwrap();
        assert_eq!(job.restore(&mut card), Err(Error::Changed));
        assert_eq!(card.error(), Some(Error::Changed));
        assert!(card.signature().is_none() && card.file_sha256().is_none());
        assert!(card.take_pages(&fs, PATH).unwrap().is_none());
    }
}

#[test]
fn cancelling_the_card_does_not_leave_a_second_file_pin() {
    let mut fs = volume();
    let original = Arc::downgrade(&fs.file_version(PATH).unwrap());
    let (card, mut content, mut digest) = review(&fs);
    drop(card);
    assert!(content.advance() && digest.advance());
    drop(content);
    fs.remove_path(PATH).unwrap();
    assert!(original.upgrade().is_none());
    assert!(digest.advance());
}

#[test]
fn a_correct_file_checksum_does_not_accept_modified_signed_content() {
    let mut fs = volume();
    let mut changed = APP.to_vec();
    changed[10] ^= 1;
    fs.replace_file_path(PATH, &changed).unwrap();
    let (mut card, mut content, mut digest) = review(&fs);
    while !content.advance() {}
    while !digest.advance() {}
    content.join(digest).unwrap().restore(&mut card).unwrap();
    assert_eq!(card.file_sha256(), Some(Sha256::digest(&changed).into()));
    assert_eq!(card.signature(), Some(Signature::Invalid));
    assert!(card.take_pages(&fs, PATH).unwrap().is_none());
}

#[test]
fn a_range_source_never_uses_two_readers() {
    struct Disk;
    impl FileSource for Disk {
        fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
            panic!("no snapshot")
        }
        fn range_len(&self) -> Option<usize> {
            Some(APP.len())
        }
        fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
            out.copy_from_slice(&APP[at..at + out.len()]);
            Ok(out.len())
        }
    }
    let mut fs = volume();
    fs.remove_path(PATH).unwrap();
    fs.install_source(PATH, APP.len(), Arc::new(Disk)).unwrap();
    let mut card = Preview::for_owner(&fs, PATH, APP.len()).unwrap();
    let mut job = card
        .take_scan()
        .unwrap()
        .split()
        .err()
        .expect("range source");
    while !job.advance() {}
    job.restore(&mut card).unwrap();
    assert!(matches!(card.signature(), Some(Signature::V2(_))));
    assert_eq!(card.file_sha256(), Some(Sha256::digest(APP).into()));
}
