use super::*;
use crate::store::desktop::file::{resources::Access, tests::Synthetic};
use alloc::vec;
use core::sync::atomic::Ordering;
use orbita_fs::{BlockSize, FsCapabilities, InodePermissions, VolumeId};

mod archive;

const APP: &str = "/programs/Discord";
const DATA: &str = "/programs/.Discord.files/icudtl.dat";

fn add(fs: &mut MemoryVolume, path: &str, bytes: usize, mode: u16) -> Arc<Synthetic> {
    let folder = path.rsplit_once('/').unwrap().0;
    fs.create_dir_all(folder).unwrap();
    let input = Synthetic::new(bytes);
    fs.install_source(path, bytes, input.clone()).unwrap();
    for (name, perms) in [(folder, 0o555), (path, mode)] {
        fs.set_owner_path(name, 0, 0).unwrap();
        fs.set_permissions_path(name, InodePermissions(perms))
            .unwrap();
    }
    input
}

fn files() -> (MemoryVolume, Arc<Synthetic>, Arc<Synthetic>) {
    let mut fs = MemoryVolume::new(
        VolumeId(7),
        BlockSize(4096),
        262_144,
        FsCapabilities {
            block_size: BlockSize(4096),
            features: &[],
        },
    );
    fs.create_dir_all("/home/user").unwrap();
    let main = add(&mut fs, APP, OWNER_BYTES, 0o555);
    let module = add(&mut fs, DISK, BYTES, 0o444);
    add(&mut fs, DATA, 8192, 0o444);
    (fs, main, module)
}

fn bind(fs: &mut MemoryVolume, module: Arc<dyn FileSource>) -> Result<Plan> {
    let list = vec![("icudtl.dat".into(), fs.file_source(DATA).unwrap())];
    Plan::new(fs, 1000, APP, list)?.with_origin(fs, module)
}

fn admit(fs: &mut MemoryVolume) -> Store {
    let mut store = Store::new();
    store.insert(MAIN, vec![0x90; 4096]);
    let owner = fs.file_source(APP).unwrap();
    let library = fs.file_source(DISK).unwrap();
    store.pending.owner = Some(Rc::new(DesktopFile::open(owner).unwrap()));
    store.pending.system = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    bind(fs, library).unwrap().install(&mut store).unwrap();
    store
}

#[test]
fn exact_frozen_credential_required_even_for_identical_size() {
    let (mut fs, main, library) = files();
    assert!(bind(&mut fs, Synthetic::new(BYTES)).is_err());
    let installed = fs.file_source(DISK).unwrap();
    assert!(bind(&mut fs, library.clone()).is_err());
    assert!(bind(&mut fs, installed.clone()).is_ok());
    fs.set_permissions_path(DISK, InodePermissions(0o555))
        .unwrap();
    assert!(bind(&mut fs, installed.clone()).is_err());
    fs.set_permissions_path(DISK, InodePermissions(0o444))
        .unwrap();
    fs.set_owner_path("/programs/.Discord.tools", 1000, 0)
        .unwrap();
    assert!(bind(&mut fs, installed.clone()).is_err());
    assert_eq!(library.totals(), (0, 0));
    assert_eq!(main.totals(), (0, 0));
}

#[test]
fn no_command_no_alias_no_unverified_partial_reads() {
    let (mut fs, main, library) = files();
    let store = admit(&mut fs);
    let bound = store.resources.as_ref().unwrap();
    let access = Access::Volume(&fs);
    assert_eq!(bound.grant(&fs), Ok(()));
    assert!(bound.open(Some(&access), GUEST, GUEST, GUEST, 0).is_ok());
    for raw in [DISK, "/tmp/link", "../Discord/libffmpeg.so"] {
        assert_eq!(bound.open(Some(&access), raw, GUEST, GUEST, 0), Err(DENIED));
    }
    assert_eq!(
        bound.open(Some(&access), GUEST, GUEST, GUEST, 1),
        Err(DENIED)
    );
    assert_eq!(store.permissions(GUEST), Some(0o444));
    assert!(!store.data_file(GUEST));
    assert_eq!(store.code_file(GUEST, false).err(), Some(DENIED));
    assert_eq!(store.code_file(GUEST, true).err(), Some(DENIED));
    let member = &store.pending.files[GUEST];
    assert!(member.pages(0, 4096, 5).unwrap().is_none());
    assert_eq!(library.totals(), (0, 0));
    assert_eq!(member.read(0, 1), Err(IO));
    assert!(store.pending.failed());
    assert_eq!(bound.grant(&fs), Err(DENIED));
    assert_eq!(member.read(0, 1), Err(IO));
    assert_eq!(library.totals().1, BYTES);
    assert_eq!(main.totals(), (0, 0));
}

#[test]
fn revoked_owner_or_replaced_module_invalidates_the_dispatch() {
    let (mut fs, main, original) = files();
    let store = admit(&mut fs);
    let bound = store.resources.as_ref().unwrap();
    fs.remove_path(DISK).unwrap();
    add(&mut fs, DISK, BYTES, 0o444);
    assert_eq!(bound.grant(&fs), Err(DENIED));
    main.len.store(0, Ordering::Relaxed);
    assert!(store.pending.failed());
    assert_eq!(store.pending.files[GUEST].read(0, 1), Err(IO));
    assert_eq!(original.totals(), (0, 0));
}

#[test]
fn record_shape_preserves_the_entire_load_payload_and_both_pins_are_required() {
    let mut original = vec![0x5a; BYTES];
    let mut bytes = original.clone();
    let digest = Sha256::digest(&bytes).into();
    assert!(native(&mut bytes, SOURCE, IMAGE).is_err());
    assert_eq!(bytes, original);
    assert!(native(&mut bytes, digest, IMAGE).is_err());
    let image = Sha256::digest(&bytes).into();
    native(&mut original, digest, image).unwrap();
    assert_eq!(original, bytes);
    assert!(bytes[FIRST..LAST].iter().all(|v| *v == 0x5a));
    assert_eq!(&bytes[..8], b"ORBIMG\x04\x01");
    assert!(bytes[LAST..].iter().all(|v| *v == 0));
    assert_eq!(ROWS[4], [3, 1, 2047328, 2055520, 0, 16, 8]);
}
