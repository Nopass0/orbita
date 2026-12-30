use super::*;
use crate::image::command::{WindowProgram, tests::helper_fixture};
use alloc::sync::Arc;
use orbita_fs::{BlockSize, FsCapabilities, InodePermissions, VolumeId};

const SELECTED: &str = "/home/user/chosen";
const INPUT: &str = "/home/user/chosen/seed";

fn workspace() -> MemoryVolume {
    let mut fs = MemoryVolume::new(
        VolumeId(7),
        BlockSize(512),
        512,
        FsCapabilities {
            block_size: BlockSize(512),
            features: &[],
        },
    );
    fs.create_dir_all("/home/user/chosen/work").unwrap();
    fs.create_file_path("/home/user/private", b"secret")
        .unwrap();
    fs.create_file_path(INPUT, b"before").unwrap();
    fs
}

fn bundle() -> WindowProgram {
    WindowProgram::new(Arc::new(helper_fixture())).unwrap()
}

fn window(fs: &mut MemoryVolume) -> ParkedDesktop {
    let grant = DesktopGrant::select(fs, 1000, SELECTED).unwrap();
    ParkedDesktop::open_in(&bundle(), &[], grant, fs).unwrap()
}

#[cfg(feature = "source-key-proof")]
#[test]
fn startup_phase_observes_existing_display_progress_without_entering_the_client() {
    let mut fs = workspace();
    let mut app = window(&mut fs);
    assert_eq!(app.startup_phase(), 1);
    app.state().machine.display.as_mut().unwrap().frame.metrics.as_mut().unwrap().connected = 1;
    assert_eq!(app.startup_phase(), 2);
    app.state().machine.display.as_mut().unwrap().frame.metrics.as_mut().unwrap().initial_configure = true;
    assert_eq!(app.startup_phase(), 3);
    app.state().machine.display.as_mut().unwrap().frame.metrics.as_mut().unwrap().commits = 1;
    assert_eq!(app.startup_phase(), 4);
    assert_eq!(app.statistics().syscalls, 0);
    app.state().machine.display.as_mut().unwrap().frame.metrics = None;
    assert_eq!(app.startup_phase(), 0);
}

#[test]
fn bound_window_preserves_cwd_descriptions_and_versions_across_real_borrows() {
    let mut fs = workspace();
    let mut window = window(&mut fs);
    assert_eq!(window.machine.cwd, "/home/user");
    let (fd, copy, p) = window
        .enter(&mut fs, |app| {
            let m = &mut app.machine;
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            m.vm.write(p, b"seed\0work\0private\0").unwrap();
            let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
            let copy = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(m.files(2, [p + 10, 0, 0, 0, 0, 0]), Err(2));
            assert_eq!(m.files(0, [fd, p + 128, 2, 0, 0, 0]), Ok(2));
            assert_eq!(m.vm.read(p + 128, 2).unwrap(), b"be");
            assert_eq!(m.files(80, [p + 5, 0, 0, 0, 0, 0]), Ok(0));
            assert!(m.fs.file("/usr/lib/x86_64-linux-gnu/libm.so.6").is_ok());
            (fd, copy, p)
        })
        .unwrap();
    assert!(window.machine.desktop_files.is_none());
    assert_eq!(window.machine.cwd, "/home/user/work");
    fs.rename_path(INPUT, "/home/user/chosen/renamed").unwrap();
    fs.create_file_path(INPUT, b"replacement").unwrap();
    assert!(
        window
            .advance_canvas(&mut fs, &[], 0)
            .unwrap()
            .exit
            .is_none()
    );
    let result = window
        .enter(&mut fs, |app| {
            let m = &mut app.machine;
            assert_eq!(m.cwd, "/home/user/work");
            assert_eq!(m.files(1, [copy, p + 5, 4, 0, 0, 0]), Ok(4));
            assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(6));
            let out = m.files(2, [p, 66, 0o640, 0, 0, 0]).unwrap();
            assert_eq!(m.files(1, [out, p + 128, 2, 0, 0, 0]), Ok(2));
            m.files(1, [fd, p + 4095, 4, 0, 0, 0])
        })
        .unwrap();
    assert_eq!(result, Err(14));
    assert!(window.machine.desktop_files.is_none());
    assert_eq!(fs.read_file_path(INPUT).unwrap(), b"replacement");
    assert_eq!(
        fs.read_file_path("/home/user/chosen/renamed").unwrap(),
        b"bework"
    );
    assert_eq!(
        fs.read_file_path("/home/user/chosen/work/seed").unwrap(),
        b"be"
    );
}

#[test]
fn revocation_precedes_input_and_remains_terminal_after_permissions_return() {
    let mut fs = workspace();
    let mut window = window(&mut fs);
    fs.set_permissions_path(SELECTED, InodePermissions(0o600))
        .unwrap();
    let close = [CanvasInput::Frame(FrameInput::Closed)];
    assert!(matches!(
        window.advance_canvas(&mut fs, &close, 0),
        Err(WindowFailure::Revoked)
    ));
    assert!(window.done.is_none());
    assert!(window.machine.desktop_files.is_none());
    fs.set_permissions_path(SELECTED, InodePermissions(0o700))
        .unwrap();
    assert!(matches!(
        window.enter(&mut fs, |_| panic!("revived grant")),
        Err(WindowFailure::Revoked)
    ));
    assert_eq!(window.statistics().syscalls, 0);
}

#[test]
fn login_switch_before_mapping_or_with_open_descriptions_prevents_another_entry() {
    let mut fs = workspace();
    let pending = DesktopGrant::select(&mut fs, 1000, SELECTED).unwrap();
    let mut app = window(&mut fs);
    app.enter(&mut fs, |a| {
        let m = &mut a.machine;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"seed\0").unwrap();
        m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
    })
    .unwrap();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert!(matches!(
        ParkedDesktop::open_in(&bundle(), &[], pending, &mut fs),
        Err(WindowFailure::Revoked)
    ));
    assert!(matches!(
        app.enter(&mut fs, |_| panic!("expired login")),
        Err(WindowFailure::Revoked)
    ));
    assert_eq!(fs.read_file_path(INPUT).unwrap(), b"before");
}

#[test]
fn no_home_or_current_directory_is_implicitly_lent_to_an_isolated_window() {
    let mut fs = workspace();
    let desktop = Desktop::open_command(&bundle(), &[]).unwrap();
    let mut isolated = ParkedDesktop::isolated(desktop);
    isolated
        .enter(&mut fs, |a| {
            assert!(a.machine.desktop_files.is_none());
            assert_eq!(a.machine.cwd, "/home");
        })
        .unwrap();
}

#[test]
fn a_parked_fork_shares_an_open_offset_but_cannot_resume_an_old_login() {
    let mut fs = workspace();
    let mut app = window(&mut fs);
    let (fd, p, child) = app
        .enter(&mut fs, |a| {
            let m = &mut a.machine;
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            m.vm.write(p, b"seed\0fork\0").unwrap();
            let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
            assert_eq!(m.files(0, [fd, p + 16, 2, 0, 0, 0]), Ok(2));
            let mut regs = Registers {
                rax: 57,
                ..Default::default()
            };
            let child = m.syscall(&mut regs, [0; 6]).unwrap();
            regs.rax = child;
            m.rotate(&mut regs, false).unwrap();
            assert_eq!(m.family.pid(), child);
            a.regs = regs;
            (fd, p, child)
        })
        .unwrap();
    assert!(app.machine.desktop_files.is_none());
    app.enter(&mut fs, |a| {
        let m = &mut a.machine;
        assert_eq!(m.family.pid(), child);
        assert_eq!(m.files(1, [fd, p + 5, 4, 0, 0, 0]), Ok(4));
        m.rotate(&mut a.regs, true).unwrap();
        assert_eq!(m.family.pid(), 1);
    })
    .unwrap();
    assert_eq!(fs.read_file_path(INPUT).unwrap(), b"befork");
    app.enter(&mut fs, |a| {
        assert_eq!(a.machine.files(8, [fd, 0, 1, 0, 0, 0]), Ok(6));
    })
    .unwrap();
    fs.select_desktop_home(1001, [1; 16], false).unwrap();
    assert!(matches!(
        app.enter(&mut fs, |_| panic!("kept old family")),
        Err(WindowFailure::Revoked)
    ));
}

#[test]
fn replacing_the_granted_directory_never_reopens_it_or_the_parent() {
    let mut fs = workspace();
    let mut app = window(&mut fs);
    fs.rename_path(SELECTED, "/home/user/prior").unwrap();
    fs.create_dir_all(SELECTED).unwrap();
    fs.create_file_path(INPUT, b"new").unwrap();
    assert!(matches!(
        app.enter(&mut fs, |_| panic!("opened replacement")),
        Err(WindowFailure::Revoked)
    ));
    assert_eq!(fs.read_file_path(INPUT).unwrap(), b"new");
    assert_eq!(
        fs.read_file_path("/home/user/prior/seed").unwrap(),
        b"before"
    );
}

#[test]
fn offline_profile_binds_only_the_selected_folder_and_rechecks_before_resuming() {
    let mut fs = workspace();
    let grant = DesktopGrant::select(&mut fs, 1000, SELECTED).unwrap();
    let (root, path) = Store::from_window(&bundle()).unwrap();
    let mut app = ParkedDesktop::profile_in(root, &path, grant, &mut fs).unwrap();
    assert_eq!(app.machine.cwd, "/home/user");
    assert!(app.machine.desktop_files.is_none());
    assert!(app.machine.dial.is_none());
    assert!(app.preview.is_some());
    let (fd, p) = app
        .enter(&mut fs, |window| {
            let m = &mut window.machine;
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            m.vm.write(p, b"seed\0/home/user/private\0native").unwrap();
            let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
            assert_eq!(m.files(2, [p + 5, 0, 0, 0, 0, 0]), Err(2));
            assert_eq!(m.files(1, [fd, p + 24, 6, 0, 0, 0]), Ok(6));
            (fd, p)
        })
        .unwrap();
    assert!(app.machine.desktop_files.is_none());
    assert_eq!(fs.read_file_path(INPUT).unwrap(), b"native");
    fs.rename_path(SELECTED, "/home/user/original").unwrap();
    fs.create_dir_all(SELECTED).unwrap();
    fs.create_file_path(INPUT, b"other").unwrap();
    let status = app.enter(&mut fs, |window| {
        window.machine.files(1, [fd, p + 24, 6, 0, 0, 0])
    });
    assert!(matches!(status, Err(WindowFailure::Revoked)));
    assert_eq!(fs.read_file_path(INPUT).unwrap(), b"other");
    assert_eq!(
        fs.read_file_path("/home/user/original/seed").unwrap(),
        b"native"
    );
    assert!(matches!(
        app.enter(&mut fs, |_| ()),
        Err(WindowFailure::Revoked)
    ));
}

#[test]
fn offline_profile_refuses_a_grant_from_another_volume_before_mapping() {
    let mut fs = workspace();
    let grant = DesktopGrant::select(&mut fs, 1000, SELECTED).unwrap();
    let (root, path) = Store::from_window(&bundle()).unwrap();
    let result = ParkedDesktop::profile_in(root, &path, grant, &mut workspace());
    assert!(matches!(result, Err(ref why) if why == "desktop folder revoked"));
}

#[cfg(all(feature = "source-resources", not(target_os = "orbita")))]
mod resources;
