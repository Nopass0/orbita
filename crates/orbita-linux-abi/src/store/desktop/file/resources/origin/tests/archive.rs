use super::*;
use core::sync::atomic::{AtomicBool, AtomicUsize};
use orbita_fs::FsError;

const DISK_ARCHIVE: &str = "/programs/.Discord.files/resources/app.asar";

struct Payload {
    len: usize,
    last: u8,
    copied: AtomicUsize,
    revoked: AtomicBool,
}
impl Payload {
    fn new(len: usize, last: u8) -> Arc<Self> {
        Arc::new(Self {
            len,
            last,
            copied: AtomicUsize::new(0),
            revoked: AtomicBool::new(false),
        })
    }
}

impl FileSource for Payload {
    fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
        panic!("unexpected whole-file path")
    }
    fn range_len(&self) -> Option<usize> {
        Some(self.len)
    }
    fn range_failed(&self) -> bool {
        self.revoked.load(Ordering::Relaxed)
    }
    fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
        assert!(at + out.len() <= self.len && out.len() <= 65536);
        out.fill(0x41);
        if at + out.len() == self.len
            && let Some(last) = out.last_mut()
        {
            *last = self.last;
        }
        self.copied.fetch_add(out.len(), Ordering::Relaxed);
        Ok(out.len())
    }
}

fn setup(len: usize) -> (MemoryVolume, Arc<Payload>, Arc<Synthetic>, Arc<Synthetic>) {
    let (mut fs, owner, library) = files();
    let folder = "/programs/.Discord.files/resources";
    fs.create_dir_all(folder).unwrap();
    fs.set_owner_path(folder, 0, 0).unwrap();
    fs.set_permissions_path(folder, InodePermissions(0o555))
        .unwrap();
    let payload = Payload::new(len, 0x41);
    fs.install_source(DISK_ARCHIVE, len, payload.clone())
        .unwrap();
    fs.set_owner_path(DISK_ARCHIVE, 0, 0).unwrap();
    fs.set_permissions_path(DISK_ARCHIVE, InodePermissions(0o444))
        .unwrap();
    (fs, payload, owner, library)
}

fn plan(fs: &mut MemoryVolume, name: &str, private: bool) -> Result<Plan> {
    let entries = vec![
        ("icudtl.dat".into(), fs.file_source(DATA).unwrap()),
        (name.into(), fs.file_source(DISK_ARCHIVE).unwrap()),
    ];
    if private {
        let source = fs.file_source(DISK).unwrap();
        Plan::for_origin(fs, 1000, APP, entries, source)
    } else {
        Plan::new(fs, 1000, APP, entries)
    }
}

#[test]
fn ordinary_plans_aliases_and_other_lengths_never_gain_archive_access() {
    let (mut fs, payload, _, _) = setup(ARCHIVE_BYTES);
    assert!(plan(&mut fs, ARCHIVE, false).is_err());
    for name in [
        "app.asar",
        "resources/App.asar",
        "resources/other.asar",
        "./resources/app.asar",
    ] {
        assert!(plan(&mut fs, name, true).is_err());
    }
    assert!(plan(&mut fs, ARCHIVE, true).is_ok());
    fs.set_permissions_path(DISK_ARCHIVE, InodePermissions(0o555))
        .unwrap();
    assert!(plan(&mut fs, ARCHIVE, true).is_err());
    assert_eq!(payload.copied.load(Ordering::Relaxed), 0);
    let (mut fs, _, _, _) = setup(ARCHIVE_BYTES - 1);
    assert!(plan(&mut fs, ARCHIVE, true).is_err());
}

fn install(fs: &mut MemoryVolume) -> Store {
    let mut store = Store::new();
    store.insert(MAIN, vec![0; 4096]);
    store.pending.owner = Some(Rc::new(
        DesktopFile::open(fs.file_source(APP).unwrap()).unwrap(),
    ));
    store.pending.system = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    plan(fs, ARCHIVE, true)
        .unwrap()
        .install(&mut store)
        .unwrap();
    store
}

#[test]
fn mismatched_archive_never_supplies_a_prefix_or_executes_as_a_command() {
    let (mut fs, payload, _, _) = setup(ARCHIVE_BYTES);
    let store = install(&mut fs);
    let bound = store.resources.as_ref().unwrap();
    let member = &store.pending.files[ARCHIVE_GUEST];
    assert!(store.data_file(ARCHIVE_GUEST));
    assert!(member.read(0, 1).is_err());
    assert!(member.pages(0, 1, 5).is_err());
    assert_eq!(store.code_file(ARCHIVE_GUEST, true).err(), Some(DENIED));
    assert_eq!(payload.copied.load(Ordering::Relaxed), 0);
    let access = Access::Volume(&fs);
    for error in [IO, DENIED] {
        assert_eq!(
            bound.open(
                Some(&access),
                ARCHIVE_GUEST,
                ARCHIVE_GUEST,
                ARCHIVE_GUEST,
                0
            ),
            Err(error)
        );
        assert!(store.pending.failed());
        assert_eq!(bound.grant(&fs), Err(DENIED));
        assert!(member.read(0, 1).is_err());
        assert!(member.pages(0, 4096, 1).is_err());
        assert_eq!(payload.copied.load(Ordering::Relaxed), ARCHIVE_BYTES);
    }
}

#[test]
fn the_short_last_page_is_mandatory_for_every_trusted_archive() {
    let _ = files();
    let expected = Sha256::digest(vec![0x41; ARCHIVE_BYTES]).into();
    for last in [0x41, 0x42] {
        let payload = Payload::new(ARCHIVE_BYTES, last);
        let file = DesktopFile::open(payload.clone()).unwrap();
        let bytes = checked_archive(&file, expected);
        assert_eq!(payload.copied.load(Ordering::Relaxed), ARCHIVE_BYTES);
        if last == 0x41 {
            assert_eq!(bytes.unwrap().len(), ARCHIVE_BYTES);
            payload.revoked.store(true, Ordering::Relaxed);
            assert!(checked_archive(&file, expected).is_err());
        } else {
            assert!(bytes.is_err() && file.failed());
        }
        assert_eq!(payload.copied.load(Ordering::Relaxed), ARCHIVE_BYTES);
    }
}

#[test]
fn prior_verification_cannot_outlive_the_owner_library_or_archive() {
    let expected = Sha256::digest(vec![0x41; ARCHIVE_BYTES]).into();
    for which in 0..3 {
        let (mut fs, payload, owner, library) = setup(ARCHIVE_BYTES);
        let store = install(&mut fs);
        let bound = store.resources.as_ref().unwrap();
        let reader = bound.readers.last().unwrap();
        let member = &store.pending.files[ARCHIVE_GUEST];
        let access = Access::Volume(&fs);
        // Synthetic bytes authenticate only in this test. The open path
        // in a product never receives an alternate digest.
        let bytes = checked_archive(&reader.file, expected).unwrap();
        reader
            .archive
            .as_ref()
            .unwrap()
            .bytes
            .set(bytes.clone())
            .ok()
            .unwrap();
        #[cfg(feature = "source-resource-reuse")]
        reader.mapped.set(bytes).ok().unwrap();
        let open = || {
            bound.open(
                Some(&access),
                ARCHIVE_GUEST,
                ARCHIVE_GUEST,
                ARCHIVE_GUEST,
                0,
            )
        };
        assert_eq!(open(), Ok(()));
        assert_eq!(member.read(0, 1).unwrap()[..], [0x41]);
        assert!(member.pages(0, 1, 5).is_err());
        #[cfg(feature = "source-resource-reuse")]
        assert_eq!(
            bound
                .full_mapping(&store, Some(&access), ARCHIVE_GUEST, member)
                .unwrap()
                .len(),
            ARCHIVE_BYTES
        );
        match which {
            0 => owner.len.store(0, Ordering::Relaxed),
            1 => library.len.store(0, Ordering::Relaxed),
            _ => payload.revoked.store(true, Ordering::Relaxed),
        }
        assert!(open().is_err());
        assert!(member.read(0, 1).is_err());
        assert!(member.pages(0, 1, 1).is_err());
        #[cfg(feature = "source-resource-reuse")]
        assert!(
            bound
                .full_mapping(&store, Some(&access), ARCHIVE_GUEST, member)
                .is_err()
        );
        assert!(store.pending.failed());
        assert_eq!(payload.copied.load(Ordering::Relaxed), ARCHIVE_BYTES);
    }
}
