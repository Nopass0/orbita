//! Verified source bindings. Only the test guest exposes terminal commands.
use super::*;
use crate::dex::bootstrap::{Bootstrap, Origin};
use orbita_fs::{AccessRequest, DesktopFiles};
mod file;
mod registration;
#[cfg(any(test, all(feature = "startup-probe-usb", target_os = "uefi")))]
pub(crate) mod usb;
pub(crate) use file::ProbeFile;
use file::Selection;
#[cfg(any(
    test,
    all(
        feature = "startup-probe",
        any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
    )
))]
pub use registration::ProbeSession;
#[cfg(feature = "stream-launch")]
pub(super) use registration::stream::room;
#[cfg(feature = "stream-launch")]
pub use registration::stream::{
    StreamAction, StreamReview, StreamStop, stream_catalog, stream_review,
};
#[cfg(any(
    test,
    all(
        feature = "startup-probe",
        any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
    )
))]
type Check<T> = core::result::Result<T, SignatureError>;

#[cfg(any(
    test,
    all(
        feature = "startup-probe",
        any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
    )
))]
pub(crate) fn prepare(fs: &mut MemoryVolume, uid: u32, cwd: &str, line: &str) -> Check<Bootstrap> {
    let arg = line.strip_prefix("apk-prologue ").ok_or(Error::Storage)?;
    let (arg, attach) = arg
        .strip_prefix("--attach ")
        .map_or((arg, false), |p| (p, true));
    prepare_file(fs, uid, cwd, arg, attach)
}

#[cfg(any(
    test,
    all(
        feature = "startup-probe",
        any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
    )
))]
fn prepare_file(
    fs: &mut MemoryVolume,
    uid: u32,
    cwd: &str,
    arg: &str,
    attach: bool,
) -> Check<Bootstrap> {
    let plan = read_file(fs, uid, cwd, arg, attach)?;
    #[cfg(any(test, all(feature = "startup-probe-usb", target_os = "uefi")))]
    if arg == usb::SOURCE || cfg!(all(feature = "startup-probe-usb", target_os = "uefi")) {
        usb::require_pinned(&plan)?;
    }
    Ok(plan)
}

#[cfg(any(
    test,
    all(
        feature = "startup-probe",
        any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
    )
))]
fn read_file(
    fs: &mut MemoryVolume,
    uid: u32,
    cwd: &str,
    arg: &str,
    attach: bool,
) -> Check<Bootstrap> {
    if arg.is_empty()
        || arg.len() > 1024
        || arg.contains(char::is_whitespace)
        || arg
            .chars()
            .any(|c| !(c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '/')))
        || cwd.len() > 1024
    {
        return Err(Error::Storage.into());
    }
    let path = if arg.starts_with('/') {
        String::from(arg)
    } else {
        format!("{cwd}/{arg}")
    };
    if !user_apk(&path) {
        return Err(Error::Storage.into());
    }
    // The only trusted uid comes from the interactive desktop login. Its
    // home view checks every parent, mode, ACL, alias and file capability.
    let owned = DesktopFiles::bind(fs, uid)
        .and_then(|home| home.lookup(&path, AccessRequest::READ))
        .map_err(|_| Error::Storage)?;
    if owned.uid != uid || !owned.is_file() {
        return Err(Error::Storage.into());
    }
    let size = literal_size(fs, &path, orbita_zip::MAX_MANIFEST_REPORT)?;
    let current = fs.metadata_single_file(&path).map_err(|_| Error::Storage)?;
    if owned.inode != current.inode || owned.size_bytes != size {
        return Err(Error::Changed.into());
    }
    let input = match fs.file_source(&path) {
        Ok(source) => {
            if !attach {
                return Bootstrap::read_at(size as usize, |at, out| source.read_at(at, out).ok());
            }
            Selection::Deferred(
                fs.watch_file_source(&path, &source)
                    .map_err(|_| Error::Storage)?,
            )
        }
        Err(FsError::Unsupported) => {
            let bytes = version(fs, &path, size)?;
            if !attach {
                return Bootstrap::read_at(bytes.len(), |at, out| {
                    out.copy_from_slice(bytes.get(at..at.checked_add(out.len())?)?);
                    Some(out.len())
                });
            }
            Selection::Resident(
                fs.watch_file_version(&path, &bytes)
                    .and_then(|watch| watch.open())
                    .map_err(|_| Error::Changed)?,
            )
        }
        Err(_) => return Err(Error::Storage.into()),
    };
    let (mut plan, seal) = Bootstrap::read_attached_file(
        Origin {
            uid,
            inode: owned.inode.0,
            path,
            size: size as usize,
        },
        |at, out| input.read(at, out),
    )?;
    let context = plan.attach.as_mut().ok_or(Error::Storage)?;
    // A signed selection is not an installation. Keep the ordinary size
    // limit and the private record check even for a cold installed version.
    let installed = size <= MAX_APK as u64
        && installed_path(&plan.package).as_deref() == Some(context.source.path.as_str());
    let private = installed
        .then(|| state::checked_probe_source(fs, &plan.package, plan.verified.file_sha256))
        .transpose()?;
    context.file = Some(ProbeFile::new(input, seal, private)?);
    Ok(plan)
}

/// Register, open or forget a checked APK in the active test desktop.
/// Only an explicit open or direct prologue command may enter native code.
/// No review, ordinary installer or scripted shell path calls this entry.
#[cfg(all(
    feature = "startup-probe",
    any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
))]
pub fn probe_command(
    session: &mut ProbeSession,
    fs: &mut MemoryVolume,
    uid: u32,
    cwd: &str,
    line: &str,
) -> (u32, String) {
    probe_command_with_zone(session, fs, uid, cwd, line, crate::TimeZone::default())
}

/// Execute a diagnostic command with a snapshot of the active desktop's clock settings.
#[cfg(all(
    feature = "startup-probe",
    any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
))]
pub fn probe_command_with_zone(
    session: &mut ProbeSession,
    fs: &mut MemoryVolume,
    uid: u32,
    cwd: &str,
    line: &str,
    zone: crate::TimeZone,
) -> (u32, String) {
    let result = session.dispatch(fs, uid, cwd, line, |plan| {
        crate::activity::prologue::run(plan, zone)
    });
    match result {
        Ok(result) => result,
        Err(error) => (1, format!("APK prologue refused {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicUsize, Ordering};
    use orbita_fs::{BlockSize, FileSource, FsCapabilities, InodePermissions, VolumeId};

    const APP: &[u8] = include_bytes!("../../tests/application/Application.apk");
    const HOME: &str = "/home/user";
    const PATH: &str = "/home/user/probe.apk";
    const LINE: &str = "apk-prologue probe.apk";
    fn volume() -> MemoryVolume {
        let block = BlockSize(4096);
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            block,
            8192,
            FsCapabilities {
                block_size: block,
                features: &[],
            },
        );
        fs.create_dir_all(HOME).unwrap();
        fs
    }

    #[test]
    fn explicit_probe_uses_the_active_login_and_unaliased_regular_file() {
        let mut fs = volume();
        fs.replace_file_path(PATH, APP).unwrap();
        let rev = fs.revision();
        let plan = prepare(&mut fs, 1000, HOME, LINE).unwrap();
        assert_eq!(plan.package, "dev.orbita.application");
        assert_eq!(fs.revision(), rev);
        assert!(prepare(&mut fs, 0, HOME, LINE).is_err());
        assert!(prepare(&mut fs, 1001, HOME, LINE).is_err());
        for line in [
            "android check-startup probe.apk",
            "apk-prologue ../user/probe.apk",
            "apk-prologue /etc/test.apk",
            "apk-prologue probe.apk >a",
            "apk-prologue probe.apk;sh",
            "apk-prologue probe.apk\n",
        ] {
            assert!(prepare(&mut fs, 1000, HOME, line).is_err());
        }
        fs.set_owner_path(PATH, 1234, 1234).unwrap();
        fs.set_permissions_path(PATH, InodePermissions(0o644))
            .unwrap();
        assert!(prepare(&mut fs, 1000, HOME, LINE).is_err());
        fs.set_owner_path(PATH, 1000, 1000).unwrap();
        fs.set_permissions_path(PATH, InodePermissions(0)).unwrap();
        assert!(prepare(&mut fs, 1000, HOME, LINE).is_err());
        fs.set_permissions_path(PATH, InodePermissions(0o4600))
            .unwrap();
        assert!(prepare(&mut fs, 1000, HOME, LINE).is_err());
        fs.set_permissions_path(PATH, InodePermissions(0o600))
            .unwrap();
        fs.create_symlink_path("/home/user/link.apk", PATH).unwrap();
        assert!(prepare(&mut fs, 1000, HOME, "apk-prologue link.apk").is_err());
        fs.create_hard_link_path(PATH, "/home/user/twin.apk")
            .unwrap();
        assert!(prepare(&mut fs, 1000, HOME, LINE).is_err());
    }

    #[test]
    fn attach_takes_one_scoped_authenticated_source() {
        let mut fs = volume();
        fs.replace_file_path(PATH, APP).unwrap();
        let line = "apk-prologue --attach probe.apk";
        let revision = fs.revision();
        let plan = prepare(&mut fs, 1000, HOME, line).unwrap();
        let a = plan.attach.unwrap();
        assert!(a.method.is_none() && a.pending.is_none());
        assert_eq!(a.source.uid, 1000);
        assert_eq!(a.source.path, PATH);
        assert_eq!(a.source.inode, fs.stat_path(PATH).unwrap().inode.0);
        assert_eq!(a.source.size, APP.len());
        assert_eq!(revision, fs.revision());
        for bad in [
            "apk-prologue --attach ",
            "apk-prologue --attach --attach probe.apk",
            "apk-prologue --attach ../user/probe.apk",
            "apk-prologue --attach probe.apk;sh",
        ] {
            assert!(prepare(&mut fs, 1000, HOME, bad).is_err());
        }
        fs.replace_file_path(PATH, b"invalid").unwrap();
        assert!(prepare(&mut fs, 1000, HOME, line).is_err());
        fs.replace_file_path(PATH, APP).unwrap();
        fs.set_owner_path(PATH, 1234, 1234).unwrap();
        assert!(prepare(&mut fs, 1000, HOME, line).is_err());
    }

    #[test]
    fn separate_logins_cannot_read_or_run_each_others_files() {
        let mut fs = volume();
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        fs.replace_file_path(PATH, APP).unwrap();
        assert!(prepare(&mut fs, 1000, HOME, LINE).is_ok());
        fs.select_desktop_home(1002, [9; 16], true).unwrap();
        assert!(prepare(&mut fs, 1000, HOME, LINE).is_err());
        assert!(prepare(&mut fs, 1002, HOME, LINE).is_err());
        // Elevation writes root-owned files. Even an elevated desktop must
        // use the login identity and cannot feed this file to the executor.
        fs.replace_file_path(PATH, APP).unwrap();
        assert_eq!(fs.stat_path(PATH).unwrap().uid, 0);
        assert!(prepare(&mut fs, 1002, HOME, LINE).is_err());
        let local = "/home/user/local.apk";
        {
            let mut home = DesktopFiles::bind(&mut fs, 1002).unwrap();
            let file = home
                .open(local, AccessRequest::WRITE, Some(0o600), true, false, false)
                .unwrap();
            home.write(file, None, APP).unwrap();
        }
        let cmd = "apk-prologue /home/user/local.apk";
        assert!(prepare(&mut fs, 1002, HOME, cmd).is_ok());
        assert!(prepare(&mut fs, 1000, HOME, cmd).is_err());
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        assert!(prepare(&mut fs, 1000, HOME, cmd).is_err());
        assert!(prepare(&mut fs, 1000, HOME, LINE).is_ok());
    }

    struct Source {
        calls: AtomicUsize,
        fail: usize,
    }
    impl FileSource for Source {
        fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
            panic!("deferred source must not load")
        }
        fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
            if self.calls.fetch_add(1, Ordering::Relaxed) + 1 == self.fail {
                return Err(FsError::InvalidHandle);
            }
            out.copy_from_slice(&APP[at..at + out.len()]);
            Ok(out.len())
        }
    }

    #[test]
    fn range_revocation_or_failed_ownership_cannot_yield_a_plan() {
        for fail in [usize::MAX, 1, 2] {
            let mut fs = volume();
            let source = Arc::new(Source {
                calls: AtomicUsize::new(0),
                fail,
            });
            fs.install_source(PATH, APP.len(), source.clone()).unwrap();
            fs.set_owner_path(PATH, 1222, 1222).unwrap();
            assert!(prepare(&mut fs, 1000, HOME, LINE).is_err());
            assert_eq!(source.calls.load(Ordering::Relaxed), 0);
            fs.set_owner_path(PATH, 1000, 1000).unwrap();
            let rev = fs.revision();
            let result = prepare(&mut fs, 1000, HOME, LINE);
            if fail == usize::MAX {
                assert!(result.is_ok());
            } else {
                assert!(matches!(result, Err(SignatureError::Input(Error::Storage))));
            }
            assert_eq!(fs.revision(), rev);
        }
    }
}
