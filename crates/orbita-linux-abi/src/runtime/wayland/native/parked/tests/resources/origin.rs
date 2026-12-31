//! Only exercise the actual ABI of a private module. No release bytes are
//! entered on the build host, including when an executable mapping succeeds.
use super::*;
use crate::store::{
    Store,
    desktop::file::{
        DesktopFile,
        resources::Access,
        tests::{Synthetic, mounted},
    },
};
use alloc::rc::Rc;
use orbita_compat::native::image::source::origin::{
    LIBRARY_BYTES, LIBRARY_PATH, OWNER_BYTES, OWNER_PATH,
};

const MAIN: &str = "/opt/Discord/Discord";
const MODULE: &str = "/opt/Discord/libffmpeg.so";
const DATA: &str = "/programs/.Discord.files/icudtl.dat";
const RX: u64 = 567_280 & !4095;

fn installed(data: Vec<u8>) -> (MemoryVolume, Store, Arc<Source>) {
    let mut volume = MemoryVolume::new(
        VolumeId(7),
        BlockSize(4096),
        262_144,
        FsCapabilities {
            block_size: BlockSize(4096),
            features: &[],
        },
    );
    volume.create_dir_all("/home/user").unwrap();
    for name in ["/programs/.Discord.tools", "/programs/.Discord.files"] {
        volume.create_dir_all(name).unwrap();
        volume.set_owner_path(name, 0, 0).unwrap();
        volume
            .set_permissions_path(name, InodePermissions(0o555))
            .unwrap();
    }
    let owner = Synthetic::new(OWNER_BYTES);
    volume
        .install_source(OWNER_PATH, OWNER_BYTES, owner.clone())
        .unwrap();
    volume.set_owner_path(OWNER_PATH, 0, 0).unwrap();
    volume
        .set_permissions_path(OWNER_PATH, InodePermissions(0o555))
        .unwrap();
    source(&mut volume, DATA, 0o444, vec![0x42; 2048]);
    let input = source(&mut volume, LIBRARY_PATH, 0o444, data);
    let items = vec![("icudtl.dat".into(), volume.file_source(DATA).unwrap())];
    let module = volume.file_source(LIBRARY_PATH).unwrap();
    let plan = Plan::new(&mut volume, 1000, OWNER_PATH, items)
        .unwrap()
        .with_origin(&volume, module)
        .unwrap();
    let mut fs = mounted(MAIN, volume.file_source(OWNER_PATH).unwrap());
    fs.pending.system = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    plan.install(&mut fs).unwrap();
    assert_eq!(owner.totals(), (0, 0));
    (volume, fs, input)
}

#[test]
fn changed_private_payload_is_not_mapped_or_retried() {
    let (volume, mut fs, input) = installed(vec![0x41; LIBRARY_BYTES]);
    let mut m = Machine::new(&mut fs, false);
    m.resource_access = Some(Access::Volume(&volume));
    let at = m.vm.allocate(4096, 4096, 3).unwrap();
    m.cwd = "/opt/Discord".into();
    m.fs.links.insert("/tmp/alias".into(), MODULE.into());
    for name in [
        "/tmp/alias",
        LIBRARY_PATH,
        "/usr/lib/libffmpeg.so",
        "../Discord/libffmpeg.so",
    ] {
        assert!(open(&mut m, at, name, 0).is_err());
    }
    assert!(open(&mut m, at, MODULE, 1).is_err());
    let fd = open(&mut m, at, "libffmpeg.so", 0).unwrap();
    assert_eq!(input.reads.load(Ordering::Relaxed), 0);
    assert_eq!(m.mmap([0, 4096, 7, 2, fd, RX]), Err(13));
    assert_eq!(input.reads.load(Ordering::Relaxed), 0);
    assert_eq!(m.mmap([0, 4096, 5, 2, fd, RX]), Err(5));
    assert_eq!(input.reads.load(Ordering::Relaxed), LIBRARY_BYTES);
    assert!(m.fs.pending.failed());
    assert_eq!(m.files(17, [fd, at, 8, 0, 0, 0]), Err(5));
    assert!(open(&mut m, at, MODULE, 0).is_err());
    assert_eq!(m.fs.code_file(MODULE, true).err(), Some(13));
    assert_eq!(input.reads.load(Ordering::Relaxed), LIBRARY_BYTES);
}

#[test]
#[ignore = "requires the reviewed release's original libffmpeg.so"]
fn verified_origin_module_maps_without_executing_code() {
    let path =
        std::env::var_os("ORBITA_ORIGIN_LIBRARY").expect("missing pinned library from full.distro");
    let raw = std::fs::read(path).unwrap();
    assert_eq!(raw.len(), LIBRARY_BYTES);
    let sample = raw[RX as usize..RX as usize + 4096].to_vec();
    let (volume, mut fs, input) = installed(raw);
    let mut m = Machine::new(&mut fs, false);
    m.resource_access = Some(Access::Volume(&volume));
    let at = m.vm.allocate(4096, 4096, 3).unwrap();
    let fd = open(&mut m, at, MODULE, 0).unwrap();
    assert_eq!(input.reads.load(Ordering::Relaxed), 0);
    assert_eq!(m.files(0, [fd, at, 8, 0, 0, 0]), Ok(8));
    assert_eq!(m.vm.read(at, 8).unwrap(), b"ORBIMG\x04\x01");
    assert_eq!(input.reads.load(Ordering::Relaxed), LIBRARY_BYTES);
    assert_eq!(m.mmap([0, 4096, 7, 2, fd, RX]), Err(13));
    let rx = m.mmap([0, 4096, 5, 2, fd, RX]).unwrap();
    assert!(m.vm.executable_at(rx));
    assert_eq!(m.vm.read(rx, 4096).unwrap(), sample);
    assert_eq!(m.fs.code_file(MODULE, false).err(), Some(13));
    assert_eq!(m.fs.code_file(MODULE, true).err(), Some(13));
    assert_eq!(input.reads.load(Ordering::Relaxed), LIBRARY_BYTES);
    input.bad.store(true, Ordering::Relaxed);
    assert!(m.fs.pending.failed());
    assert_eq!(m.fs.resources.as_ref().unwrap().grant(&volume), Err(13));
}
