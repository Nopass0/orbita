//! The private reporter has a different owner, length, source and authority
//! from the browser reporter. The switch uses sparse, checked disk fixtures.
use super::*;
use crate::store::desktop::file::resources::tools::sparse_reporter;
use orbita_compat::native::image::source::origin::{self, reporter};

const APP: &str = "/opt/Discord/Discord";
const TARGET: &str = "/opt/Discord/chrome_crashpad_handler";
const ASAR: &str = "/programs/.Discord.files/resources/app.asar";

fn files() -> (MemoryVolume, Arc<Synthetic>) {
    let mut fs = MemoryVolume::new(
        VolumeId(7), BlockSize(4096), 262_144,
        FsCapabilities { block_size: BlockSize(4096), features: &[] },
    );
    fs.create_dir_all("/home/user").unwrap();
    install(&mut fs, origin::OWNER_PATH, origin::OWNER_BYTES);
    let child = install(&mut fs, reporter::PATH, reporter::BYTES);
    for (path, bytes) in [
        (origin::LIBRARY_PATH, origin::LIBRARY_BYTES),
        (origin::ADDON_PATH, origin::ADDON_BYTES), (ASAR, origin::ARCHIVE_BYTES),
    ] {
        install(&mut fs, path, bytes);
        fs.set_permissions_path(path, InodePermissions(0o444)).unwrap();
    }
    fs.set_owner_path("/programs/.Discord.files", 0, 0).unwrap();
    fs.set_permissions_path("/programs/.Discord.files", InodePermissions(0o555)).unwrap();
    (fs, child)
}

fn prepare(fs: &mut MemoryVolume) -> Plan {
    let assets = vec![(origin::ARCHIVE.into(), fs.file_source(ASAR).unwrap())];
    let library = fs.file_source(origin::LIBRARY_PATH).unwrap();
    Plan::for_origin(fs, 1000, origin::OWNER_PATH, assets, library).unwrap()
}

fn complete(fs: &mut MemoryVolume) -> Plan {
    let addon = fs.file_source(origin::ADDON_PATH).unwrap();
    prepare(fs).with_addon(fs, addon).unwrap()
}

#[test]
fn ordinary_tool_admission_missing_addon_and_replacement_are_rejected() {
    let (mut fs, _) = files();
    let owner = fs.file_source(origin::OWNER_PATH).unwrap();
    let image = checked(fs.file_source(reporter::PATH).unwrap());
    assert!(Queued::new(&fs, 1000, origin::OWNER, reporter::NAME, image).is_err());
    let tool = sparse_reporter(&fs, owner.clone());
    assert!(Plan::with_tool(&mut fs, 1000, origin::OWNER_PATH, Vec::new(), tool).is_err());
    let tool = sparse_reporter(&fs, owner.clone());
    assert!(prepare(&mut fs).with_origin_reporter(&fs, tool).is_err());
    let other = sparse_reporter(&fs, Synthetic::new(origin::OWNER_BYTES));
    assert!(complete(&mut fs).with_origin_reporter(&fs, other).is_err());
    let tool = sparse_reporter(&fs, owner);
    fs.remove_path(reporter::PATH).unwrap();
    install(&mut fs, reporter::PATH, reporter::BYTES);
    assert!(complete(&mut fs).with_origin_reporter(&fs, tool).is_err());
}

#[test]
fn switch_requires_live_owner_archive_and_literal_name() {
    let (mut volume, child) = files();
    let version = volume.file_source(origin::OWNER_PATH).unwrap();
    let tool = sparse_reporter(&volume, version.clone());
    let plan = complete(&mut volume).with_origin_reporter(&volume, tool).unwrap();
    let mut fs = mounted(APP, version.clone());
    fs.pending.system = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    plan.install(&mut fs).unwrap();
    let mut m = Machine::new(&mut fs, false);
    let mut r = checked(version).enter(&mut m, &[APP.into()], &[]).unwrap();
    m.cwd = "/opt/Discord".into();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    r.rax = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_ne!(m.family.pid(), 1);
    put(&mut m, p, TARGET);
    let before = child.totals();
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    m.resource_access = Some(Access::Volume(&volume));
    m.fs.links.insert("/tmp/alias".into(), TARGET.into());
    for name in ["/tmp/alias", REPORTER, "././chrome_crashpad_handler"] {
        put(&mut m, p, name);
        assert!(m.execve(&mut r, p, 0, 0).is_err());
    }
    put(&mut m, p, TARGET);
    let archive = m.fs.pending.origin.take();
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    m.fs.pending.origin = archive;
    let owner = m.fs.pending.owner.take();
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    m.fs.pending.owner = owner;
    assert_eq!(child.totals(), before);
    assert_eq!(m.execve(&mut r, p, 0, 0), Ok(0));
    assert_eq!(m.fs.resolve(PROC).unwrap(), TARGET);
    assert_eq!(m.fs.code_file(TARGET, false).err(), Some(13));
    assert!((1..65536).contains(&(child.totals().1 - before.1)));
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.fs.resolve(PROC).unwrap(), APP);
}
