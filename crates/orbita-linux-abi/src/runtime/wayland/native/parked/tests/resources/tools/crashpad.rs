//! Exercise the private volume, caller and exec gates with sparse inputs.
//! This is independent of the exact four-load reader and page-table tests.
use super::*;
use crate::store::desktop::file::{
    DesktopFile, resources::Access, tests::{Synthetic, mounted},
};
use alloc::rc::Rc;
use orbita_compat::native::image::source::crashpad::{OWNER, HANDLER, BROWSER_BYTES, HANDLER_BYTES};

const MAIN: &str = "/programs/yandex_browser";
const BROWSER: &str = "/opt/yandex_browser/yandex_browser";
const CHILD: &str = "/programs/.yandex_browser.tools/chrome_crashpad_handler";
const REPORTER: &str = "/opt/yandex_browser/chrome_crashpad_handler";
const PROC: &str = "/proc/self/exe";

fn install(fs: &mut MemoryVolume, name: &str, bytes: usize) -> Arc<Synthetic> {
    let dir = name.rsplit_once('/').unwrap().0;
    fs.create_dir_all(dir).unwrap();
    let source = Synthetic::new(bytes);
    fs.install_source(name, bytes, source.clone()).unwrap();
    for path in [dir, name] {
        fs.set_owner_path(path, 0, 0).unwrap();
        fs.set_permissions_path(path, InodePermissions(0o555)).unwrap();
    }
    source
}

fn browser() -> MemoryVolume {
    let mut fs = MemoryVolume::new(
        VolumeId(7), BlockSize(4096), 262_144,
        FsCapabilities { block_size: BlockSize(4096), features: &[] },
    );
    fs.create_dir_all("/home/user").unwrap();
    install(&mut fs, MAIN, BROWSER_BYTES);
    fs
}

#[test]
fn same_length_siblings_do_not_authorize_another_name_or_owner() {
    let mut fs = browser();
    for (owner, name) in [
        ("other", HANDLER), (OWNER, "other"), ("Yandex_browser", HANDLER),
        (OWNER, "Chrome_Crashpad_Handler"), (OWNER, "updater_bootstrap"),
    ] {
        let path = format!("/programs/.{owner}.tools/{name}");
        install(&mut fs, &path, HANDLER_BYTES);
        let image = checked(fs.file_source(&path).unwrap());
        assert!(Queued::new(&fs, 1000, owner, name, image).is_err());
    }
}

#[test]
fn helper_requires_the_same_live_browser_image_and_inherits_no_authority_from_argv() {
    let mut volume = browser();
    let source = install(&mut volume, CHILD, HANDLER_BYTES);
    let image = checked(volume.file_source(CHILD).unwrap());
    let child = Queued::new(&volume, 1000, OWNER, HANDLER, image).unwrap();
    let plan = Plan::with_tool(&mut volume, 1000, MAIN, Vec::new(), Box::new(child)).unwrap();
    let version = volume.file_source(MAIN).unwrap();
    let mut fs = mounted(BROWSER, version.clone());
    // An independent live reader stands in for the indexed archive owner.
    fs.pending.system = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    plan.install(&mut fs).unwrap();
    let mut m = Machine::new(&mut fs, false);
    let mut r = checked(version).enter(&mut m, &[BROWSER.into()], &[]).unwrap();
    m.cwd = "/opt/yandex_browser".into();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    put(&mut m, p, REPORTER);
    let before = source.totals();
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    m.resource_access = Some(Access::Volume(&volume));
    m.fs.links.insert("/tmp/alias".into(), REPORTER.into());
    put(&mut m, p + 128, REPORTER);
    m.vm.put(p + 256, p + 128).unwrap();
    for other in ["/tmp/alias", "././chrome_crashpad_handler", "/opt/other/chrome_crashpad_handler"] {
        put(&mut m, p, other);
        assert!(m.execve(&mut r, p, p + 256, 0).is_err());
    }
    put(&mut m, p, REPORTER);
    m.fs.links.insert(PROC.into(), REPORTER.into());
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    m.fs.links.insert(PROC.into(), BROWSER.into());
    let owner = m.fs.pending.owner.take();
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    m.fs.pending.owner = owner;
    let system = m.fs.pending.system.take();
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    m.fs.pending.system = system;
    assert_eq!(source.totals(), before);
    put(&mut m, p + 128, "different_argv_zero");
    assert_eq!(m.execve(&mut r, p, p + 256, 0), Ok(0));
    assert_eq!(m.fs.resolve(PROC).unwrap(), REPORTER);
    assert_eq!(&m.fs.file("/proc/self/cmdline").unwrap()[..], b"different_argv_zero\0");
    let bytes = source.totals().1 - before.1;
    assert!(bytes > 0 && bytes < 65536);
    assert_eq!(m.fs.code_file(REPORTER, false).err(), Some(13));
}

#[cfg(feature = "source-widget")]
mod widget;

#[cfg(feature = "source-origin-reporter")]
mod origin;
