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
    assert!(native(&mut bytes, &MEDIA).is_err());
    assert_eq!(bytes, original);
    assert!(
        native(
            &mut bytes,
            &Layout {
                original: digest,
                ..MEDIA
            }
        )
        .is_err()
    );
    let image = Sha256::digest(&bytes).into();
    native(
        &mut original,
        &Layout {
            original: digest,
            expected: image,
            ..MEDIA
        },
    )
    .unwrap();
    assert_eq!(original, bytes);
    assert!(bytes[FIRST..LAST].iter().all(|v| *v == 0x5a));
    assert_eq!(&bytes[..8], b"ORBIMG\x04\x01");
    assert!(bytes[LAST..].iter().all(|v| *v == 0));
    assert_eq!(ROWS[4], [3, 1, 2047328, 2055520, 0, 16, 8]);
}

#[cfg(feature = "source-origin-addon")]
#[test]
fn addon_preserves_the_initialized_tls_and_the_nonzero_entry() {
    let profile = addon::PROFILE;
    let mut raw = vec![0x63; profile.bytes];
    let mut bytes = raw.clone();
    assert_eq!(native(&mut bytes, &profile), Err(IO));
    assert_eq!(raw, bytes);
    let original = Sha256::digest(&raw).into();
    assert_eq!(
        native(
            &mut bytes,
            &Layout {
                original,
                ..addon::PROFILE
            }
        ),
        Err(IO)
    );
    let expected = Sha256::digest(&bytes).into();
    native(
        &mut raw,
        &Layout {
            original,
            expected,
            ..addon::PROFILE
        },
    )
    .unwrap();
    assert_eq!(raw, bytes);
    assert_eq!(&bytes[8..12], &352_960_u32.to_le_bytes());
    assert_eq!(profile.rows[5], [3, 1, 5_475_088, 5_479_184, 152, 736, 8]);
    assert!(
        bytes[profile.first..profile.last]
            .iter()
            .all(|b| *b == 0x63)
    );
    assert!(bytes[profile.last..].iter().all(|b| *b == 0));
}

#[cfg(feature = "source-origin-addon")]
#[test]
fn addon_rejects_an_unrelated_handle_a_missing_archive_and_replacement() {
    let (mut fs, _main, _media) = files();
    let profile = addon::PROFILE;
    let extra = add(&mut fs, profile.disk, profile.bytes, 0o444);
    let source = fs.file_source(profile.disk).unwrap();
    let media = fs.file_source(DISK).unwrap();
    assert!(
        bind(&mut fs, media.clone())
            .unwrap()
            .with_addon(&fs, source.clone())
            .is_err()
    );
    let archive = "/programs/.Discord.files/resources/app.asar";
    add(&mut fs, archive, ARCHIVE_BYTES, 0o444);
    let prepare = |fs: &mut MemoryVolume| {
        let files = vec![(ARCHIVE.into(), fs.file_source(archive).unwrap())];
        Plan::for_origin(fs, 1000, APP, files, media.clone()).unwrap()
    };
    assert!(
        prepare(&mut fs)
            .with_addon(&fs, Synthetic::new(profile.bytes))
            .is_err()
    );
    let plan = prepare(&mut fs).with_addon(&fs, source.clone()).unwrap();
    assert!(plan.with_addon(&fs, source.clone()).is_err());
    let mut store = Store::new();
    store.insert(MAIN, vec![0x90; 4096]);
    let owner = fs.file_source(APP).unwrap();
    store.pending.owner = Some(Rc::new(DesktopFile::open(owner).unwrap()));
    store.pending.system = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    let plan = prepare(&mut fs).with_addon(&fs, source).unwrap();
    plan.install(&mut store).unwrap();
    let bound = store.resources.as_ref().unwrap();
    assert_eq!(bound.grant(&fs), Ok(()));
    assert_eq!(extra.totals(), (0, 0));
    fs.remove_path(profile.disk).unwrap();
    add(&mut fs, profile.disk, profile.bytes, 0o444);
    assert_eq!(bound.grant(&fs), Err(DENIED));
    let access = Access::Volume(&fs);
    let key = profile.guest;
    assert_eq!(bound.open(Some(&access), key, key, key, 0), Err(DENIED));
    extra.len.store(0, Ordering::Relaxed);
    assert!(store.pending.failed());
    for key in [GUEST, profile.guest, ARCHIVE_GUEST] {
        assert!(store.pending.files[key].read(0, 1).is_err());
    }
    assert_eq!(extra.totals(), (0, 0));
}
