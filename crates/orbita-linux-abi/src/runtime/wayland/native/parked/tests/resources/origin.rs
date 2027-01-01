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
    ARCHIVE, ARCHIVE_BYTES, LIBRARY_BYTES, LIBRARY_PATH, OWNER_BYTES, OWNER_PATH,
};

const MAIN: &str = "/opt/Discord/Discord";
const MODULE: &str = "/opt/Discord/libffmpeg.so";
const DATA: &str = "/programs/.Discord.files/icudtl.dat";
const RX: u64 = 567_280 & !4095;

const ARCHIVE_DISK: &str = "/programs/.Discord.files/resources/app.asar";
const ARCHIVE_PATH: &str = "/opt/Discord/resources/app.asar";

fn installed(
    data: Vec<u8>,
    archive: Option<Vec<u8>>,
) -> (MemoryVolume, Store, Arc<Source>, Option<Arc<Source>>) {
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
    let mut items = vec![("icudtl.dat".into(), volume.file_source(DATA).unwrap())];
    let asset = archive.map(|bytes| {
        let folder = "/programs/.Discord.files/resources";
        volume.create_dir_all(folder).unwrap();
        volume.set_owner_path(folder, 0, 0).unwrap();
        volume
            .set_permissions_path(folder, InodePermissions(0o555))
            .unwrap();
        let payload = source(&mut volume, ARCHIVE_DISK, 0o444, bytes);
        items.push((ARCHIVE.into(), volume.file_source(ARCHIVE_DISK).unwrap()));
        payload
    });
    let module = volume.file_source(LIBRARY_PATH).unwrap();
    let plan = Plan::for_origin(&mut volume, 1000, OWNER_PATH, items, module).unwrap();
    let mut fs = mounted(MAIN, volume.file_source(OWNER_PATH).unwrap());
    fs.pending.system = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    plan.install(&mut fs).unwrap();
    assert_eq!(owner.totals(), (0, 0));
    (volume, fs, input, asset)
}

#[test]
fn changed_private_payload_is_not_mapped_or_retried() {
    let (volume, mut fs, input, _) = installed(vec![0x41; LIBRARY_BYTES], None);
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
    let (volume, mut fs, input, _) = installed(raw, None);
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

#[cfg(feature = "source-key-proof")]
#[test]
fn sampled_archive_delivery_neither_opens_data_nor_authorizes_altered_bytes() {
    let (volume, mut fs, _, asset) =
        installed(vec![0x41; LIBRARY_BYTES], Some(vec![0x42; ARCHIVE_BYTES]));
    let asset = asset.unwrap();
    let mut m = Machine::new(&mut fs, false);
    m.resource_access = Some(Access::Volume(&volume));
    let at = m.vm.allocate(4096, 4096, 3).unwrap();
    for _ in 0..2 {
        assert_eq!(m.fs.resources.as_ref().unwrap().archive_counts(), [0; 3]);
    }
    assert_eq!(asset.reads.load(Ordering::Relaxed), 0);
    assert!(open(&mut m, at, ARCHIVE_PATH, 0).is_err());
    assert_eq!(m.fs.resources.as_ref().unwrap().archive_counts(), [0; 3]);
    assert_eq!(asset.reads.load(Ordering::Relaxed), ARCHIVE_BYTES);
    assert!(m.fs.pending.failed());
}

#[test]
#[ignore = "requires the reviewed release's original app.asar and libffmpeg.so"]
fn exact_archive_bytes_reach_reads_and_read_only_mappings_without_running_scripts() {
    let archive = std::fs::read(std::env::var_os("ORBITA_ORIGIN_ARCHIVE").unwrap()).unwrap();
    let library = std::fs::read(std::env::var_os("ORBITA_ORIGIN_LIBRARY").unwrap()).unwrap();
    assert_eq!(archive.len(), ARCHIVE_BYTES);
    let (volume, mut fs, module, asset) = installed(library, Some(archive));
    let asset = asset.unwrap();
    let mut m = Machine::new(&mut fs, false);
    m.resource_access = Some(Access::Volume(&volume));
    let at = m.vm.allocate(4096, 4096, 3).unwrap();
    assert_eq!(asset.reads.load(Ordering::Relaxed), 0);
    assert!(open(&mut m, at, ARCHIVE_PATH, 1).is_err());
    let fd = open(&mut m, at, ARCHIVE_PATH, 0).unwrap();
    assert_eq!(asset.reads.load(Ordering::Relaxed), ARCHIVE_BYTES);
    assert_eq!(m.files(0, [fd, at, 97, 0, 0, 0]), Ok(97));
    assert_eq!(m.vm.read(at, 97).unwrap(), &asset.bytes[..97]);
    // A single pread or read can exceed the ordinary scratch buffer.
    // Check the cursor and the entire delivered range on the real archive.
    let len = (1 << 20) + 117usize;
    let dst = m.vm.allocate((1 << 20) + 4096, 4096, 3).unwrap() + 31;
    let pos = 3742usize;
    assert_eq!(
        m.files(17, [fd, dst, len as u64, pos as u64, 0, 0]),
        Ok(len as u64)
    );
    assert_eq!(m.vm.read(dst, len).unwrap(), &asset.bytes[pos..pos + len]);
    assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(97));
    assert_eq!(m.files(0, [fd, u64::MAX, len as u64, 0, 0, 0]), Err(14));
    assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(97));
    assert_eq!(m.files(0, [fd, dst, len as u64, 0, 0, 0]), Ok(len as u64));
    assert_eq!(m.vm.read(dst, len).unwrap(), &asset.bytes[97..97 + len]);
    assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(97 + len as u64));
    let page = ARCHIVE_BYTES & !4095;
    let tail = ARCHIVE_BYTES - page;
    let start = m.mmap([0, tail as u64, 1, 2, fd, page as u64]).unwrap();
    assert_eq!(m.vm.read(start, tail).unwrap(), &asset.bytes[page..]);
    #[cfg(feature = "source-key-proof")]
    assert_eq!(
        m.fs.resources.as_ref().unwrap().archive_counts(),
        [1, 97 + 2 * len as u64, tail as u64],
    );
    assert!(m.mmap([0, 4096, 5, 2, fd, 0]).is_err());
    assert_eq!(m.fs.code_file(ARCHIVE_PATH, true).err(), Some(13));
    assert_eq!(asset.reads.load(Ordering::Relaxed), ARCHIVE_BYTES);
    module.bad.store(true, Ordering::Relaxed);
    assert!(m.files(0, [fd, at, 1, 0, 0, 0]).is_err());
    assert!(m.mmap([0, 4096, 1, 2, fd, 0]).is_err());
}
