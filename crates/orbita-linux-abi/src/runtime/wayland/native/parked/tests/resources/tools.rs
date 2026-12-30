//! Exercise the same disk gate, stopped desktop, descriptor and atomic
//! process switch as a bound child. No unchecked image constructor.
use super::*;
use crate::store::desktop::file::tests::disk::checked;
use crate::store::desktop::file::resources::tools::Queued;

#[cfg(feature = "source-crashpad")]
mod crashpad;

const TOOL: &str = "/programs/.player.tools/worker";
const GUEST: &str = "/opt/player/worker";

fn tree() -> (MemoryVolume, Arc<Source>) {
    let mut fs = MemoryVolume::new(
        VolumeId(7), BlockSize(4096), 1024,
        FsCapabilities { block_size: BlockSize(4096), features: &[] },
    );
    fs.create_dir_all("/home/user/chosen/work").unwrap();
    inputs(&mut fs, b"channel=stable\n");
    let dir = "/programs/.player.tools";
    fs.create_dir_all(dir).unwrap();
    fs.set_owner_path(dir, 0, 0).unwrap();
    fs.set_permissions_path(dir, InodePermissions(0o555)).unwrap();
    let file = source(&mut fs, TOOL, 0o555, vec![0x48; 1 << 20]);
    (fs, file)
}

fn queued(fs: &MemoryVolume) -> Box<Queued> {
    let main = checked(fs.file_source(TOOL).unwrap());
    Box::new(Queued::new(fs, 1000, "player", "worker", main).unwrap())
}

fn ready(folder: bool, data: bool) -> (MemoryVolume, ParkedDesktop, Arc<Source>) {
    let (mut fs, file) = tree();
    let tool = queued(&fs);
    let files = if data { vec![("launcher.conf".into(), fs.file_source(CONFIG).unwrap())] }
        else { Vec::new() };
    let plan = Plan::with_tool(&mut fs, 1000, PROGRAM, files, tool).unwrap();
    let mut w = if folder { window(&mut fs) }
        else { ParkedDesktop::isolated(Desktop::command(&bundle(), &[], None).unwrap()) };
    let m = &mut w.state().machine;
    m.fs.insert(plan.path(), vec![0x90; 4096]);
    m.fs.links.insert("/proc/self/exe".into(), plan.path().into());
    plan.install(&mut m.fs).unwrap();
    m.cwd = "/opt/player".into();
    (fs, w, file)
}

#[test]
fn fork_exec_uses_checked_ranges_preserves_parent_and_does_not_trust_argv_zero() {
    let (mut fs, mut window, file) = ready(false, true);
    let admitted = file.reads.load(Ordering::Relaxed);
    assert_eq!(admitted, 4789);
    window.enter(&mut fs, |app| {
        let m = &mut app.machine;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        #[cfg(feature = "source-reexec")]
        assert!(m.fs.pending.selected.is_none());
        let keep = open(m, p, "launcher.conf", 0).unwrap();
        let close = open(m, p, "launcher.conf", 0x8_0000).unwrap();
        let mut regs = Registers { rax: 57, ..Default::default() };
        let pid = m.syscall(&mut regs, [0; 6]).unwrap();
        regs.rax = pid;
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.family.pid(), pid);
        put(m, p, "./worker");
        put(m, p + 64, "decoy");
        m.vm.write(p + 128, &(p + 64).to_le_bytes()).unwrap();
        m.vm.write(p + 136, &[0; 8]).unwrap();
        assert_eq!(m.execve(&mut regs, p, p + 128, 0), Ok(0));
        assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), GUEST);
        #[cfg(feature = "source-reexec")]
        assert!(m.fs.pending.selected.is_none());
        assert_eq!(m.family.pid(), pid);
        assert!(m.vm.has_primary());
        let bytes = file.reads.load(Ordering::Relaxed);
        assert!(bytes > admitted && bytes < 65536);
        let q = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(m.files(0, [close, q + 256, 1, 0, 0, 0]), Err(9));
        assert_eq!(m.files(0, [keep, q + 256, 1, 0, 0, 0]), Ok(1));
        let exe = open(m, q, "/proc/self/exe", 0).unwrap();
        assert_eq!(m.files(17, [exe, q + 256, 4, 50432, 0, 0]), Ok(4));
        assert_eq!(m.vm.read(q + 256, 4).unwrap(), [0x48; 4]);
        assert!(m.mmap([0, 4096, 5, 2, exe, 0]).is_err());
        let data = open(m, q, "launcher.conf", 0).unwrap();
        assert_eq!(m.files(0, [data, q + 256, 15, 0, 0, 0]), Ok(15));
        m.rotate(&mut regs, true).unwrap();
        assert_eq!(m.family.pid(), 1);
        assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), "/opt/player/player");
        assert!(!m.vm.has_primary());
        assert_eq!(m.files(0, [close, p + 256, 1, 0, 0, 0]), Ok(1));
    }).unwrap();
}

#[test]
fn data_aliases_and_removed_tool_authority_cannot_become_programs() {
    let (mut fs, mut window, file) = ready(false, true);
    window.enter(&mut fs, |app| {
        let m = &mut app.machine;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let bytes = file.reads.load(Ordering::Relaxed);
        m.fs.links.insert("/tmp/alias".into(), GUEST.into());
        for path in ["../player/worker", "worker/", "././worker", "/tmp/alias", "/opt//player/worker", TOOL,
                     "/programs/player.tools/worker", "launcher.conf", "/opt/other/worker"] {
            put(m, p, path);
            assert!(m.execve(&mut Registers::default(), p, 0, 0).is_err(), "{path}");
        }
        assert!(m.fs.code_file(GUEST, false).is_err());
        assert!(m.fs.code_file(GUEST, true).is_err());
        assert!(open(m, p, "worker", 2).is_err());
        put(m, p, "worker");
        m.fs.modes.insert(GUEST.into(), 0o444);
        assert_eq!(m.execve(&mut Registers::default(), p, 0, 0), Err(13));
        m.fs.modes.insert(GUEST.into(), 0o555);
        m.fs.pending.files.remove(GUEST);
        assert_eq!(m.execve(&mut Registers::default(), p, 0, 0), Err(13));
        assert_eq!(file.reads.load(Ordering::Relaxed), bytes);
    }).unwrap();
}

#[test]
fn permission_login_and_device_loss_revoke_isolated_and_granted_turns() {
    for folder in [false, true] {
        for kind in 0..5 {
            let (mut fs, mut w, file) = ready(folder, false);
            w.enter(&mut fs, |_| ()).unwrap();
            match kind {
                0 => file.bad.store(true, Ordering::Relaxed),
                1 => fs.set_permissions_path(TOOL, InodePermissions(0o444)).unwrap(),
                2 => fs.set_permissions_path("/programs/.player.tools", InodePermissions(0o755)).unwrap(),
                3 => fs.select_desktop_home(1001, [1; 16], false).unwrap(),
                _ => {
                    let inode = fs.metadata_literal_file(TOOL).unwrap().inode;
                    let dir = "/programs/.player.tools";
                    fs.rename_path(dir, "/programs/.previous").unwrap();
                    fs.create_dir_all(dir).unwrap();
                    fs.set_owner_path(dir, 0, 0).unwrap();
                    fs.set_permissions_path(dir, InodePermissions(0o555)).unwrap();
                    fs.rename_path("/programs/.previous/worker", TOOL).unwrap();
                    assert_eq!(fs.metadata_literal_file(TOOL).unwrap().inode, inode);
                }
            }
            assert!(matches!(w.enter(&mut fs, |_| panic!("revoked")), Err(WindowFailure::Revoked)));
            assert!(matches!(w.enter(&mut fs, |_| panic!("revived")), Err(WindowFailure::Revoked)));
        }
    }
}

#[test]
fn a_failed_loader_restores_the_exact_previous_image() {
    let (mut fs, mut window, _) = ready(false, false);
    window.enter(&mut fs, |app| {
        let m = &mut app.machine;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        put(m, p, GUEST);
        m.vm.write(p + 128, b"previous").unwrap();
        let mut regs = Registers { rip: 0x123, ..Default::default() };
        let interpreter = crate::image::command::INTERPRETER;
        let loader = m.fs.files.remove(interpreter).unwrap();
        assert_eq!(m.execve(&mut regs, p, 0, 0), Err(8));
        assert_eq!(regs.rip, 0x123);
        assert_eq!(m.vm.read(p + 128, 8).unwrap(), b"previous");
        assert!(!m.vm.has_primary());
        m.fs.files.insert(interpreter.into(), loader);
        assert_eq!(m.execve(&mut regs, p, 0, 0), Ok(0));
    }).unwrap();
}

#[test]
fn source_identity_and_owner_are_checked_again_before_publication() {
    let (mut fs, _) = tree();
    let source = fs.file_source(TOOL).unwrap();
    for name in ["../worker", "player", "worker.so", "worker.orbimg", "telegram"] {
        assert!(Queued::new(&fs, 1000, "player", name, checked(source.clone())).is_err());
    }
    let stale = queued(&fs);
    assert!(Plan::with_tool(&mut fs, 1000, "/programs/other", Vec::new(), stale).is_err());
    let stale = queued(&fs);
    fs.remove_path(TOOL).unwrap();
    fs.install_source(TOOL, 1 << 20, source).unwrap();
    fs.set_owner_path(TOOL, 0, 0).unwrap();
    fs.set_permissions_path(TOOL, InodePermissions(0o555)).unwrap();
    assert!(Plan::with_tool(&mut fs, 1000, PROGRAM, Vec::new(), stale).is_err());
}

#[cfg(feature = "source-tool-network")]
#[test]
fn online_uses_the_same_grants_for_main_tool_and_full_resource_set_on_every_turn() {
    use crate::kernel::tcp::stack::Access;
    struct Owner;
    impl Access for Owner {
        fn apply<T>(_: impl FnOnce(&mut orbita_net::NetworkStack) -> Result<T, i32>) -> Result<T, i32> {
            panic!("no network operation before a selected program asks")
        }
        fn allow(_: &orbita_net::NetworkStack, _: core::net::SocketAddr) -> bool {
            panic!("no dial on admission")
        }
    }
    use sha2::{Digest, Sha256};
    let expected = [("launcher.conf", Sha256::digest(b"channel=stable\n").into())];
    let (fs, mut folder, _) = ready(true, true);
    assert!(folder.enable_network::<Owner>(&fs, Default::default(), &expected).is_err());
    let (fs, mut isolated, _) = ready(false, true);
    for pins in [&[][..], &[("launcher.conf", [0; 32])], &[("other.conf", expected[0].1)]] {
        assert!(isolated.enable_network::<Owner>(&fs, Default::default(), pins).is_err());
        assert!(isolated.machine.resolver.is_none() && isolated.machine.dial.is_none());
    }
    for kind in 0..5 {
        let (mut fs, mut w, file) = ready(false, true);
        w.enable_network::<Owner>(&fs, Default::default(), &expected).unwrap();
        assert!(w.enable_network::<Owner>(&fs, Default::default(), &expected).is_err());
        w.enter(&mut fs, |app| {
            assert!(app.machine.dial.is_some());
            assert!(app.machine.resolver.is_some());
            assert!(app.machine.fs.file("/etc/resolv.conf").is_ok());
        }).unwrap();
        match kind {
            0 => file.bad.store(true, Ordering::Relaxed),
            1 => fs.set_permissions_path(TOOL, InodePermissions(0o444)).unwrap(),
            2 => fs.set_permissions_path(CONFIG, InodePermissions(0o000)).unwrap(),
            3 => fs.select_desktop_home(1001, [1; 16], false).unwrap(),
            _ => fs.set_permissions_path(PROGRAM, InodePermissions(0o444)).unwrap(),
        }
        assert!(matches!(w.enter(&mut fs, |_| panic!("revoked")), Err(WindowFailure::Revoked)));
        if kind == 2 {
            fs.set_permissions_path(CONFIG, InodePermissions(0o444)).unwrap();
        }
        assert!(matches!(w.enter(&mut fs, |_| panic!("revived")), Err(WindowFailure::Revoked)));
    }
}

#[cfg(feature = "source-tool-network")]
#[test]
fn the_checked_companion_inherits_only_the_active_jobs_dns_and_tcp() {
    use crate::kernel::tcp::stack::Access;
    use sha2::{Digest, Sha256};
    struct Owner;
    impl Access for Owner {
        fn apply<T>(op: impl FnOnce(&mut orbita_net::NetworkStack) -> Result<T, i32>) -> Result<T, i32> {
            op(&mut orbita_net::NetworkStack::new())
        }
        fn allow(_: &orbita_net::NetworkStack, _: core::net::SocketAddr) -> bool {
            panic!("opening a descriptor does not dial")
        }
    }
    let pins = [("launcher.conf", Sha256::digest(b"channel=stable\n").into())];
    for granted in [false, true, false] {
        let (mut fs, mut w, _) = ready(false, true);
        if granted {
            w.enable_network::<Owner>(&fs, Default::default(), &pins).unwrap();
        }
        w.enter(&mut fs, |app| {
            let m = &mut app.machine;
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            let mut regs = Registers { rax: 57, ..Default::default() };
            let pid = m.syscall(&mut regs, [0; 6]).unwrap();
            regs.rax = pid;
            m.rotate(&mut regs, false).unwrap();
            assert_eq!(m.family.pid(), pid);
            put(m, p, "./worker");
            assert_eq!(m.execve(&mut regs, p, 0, 0), Ok(0));
            assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), GUEST);
            assert_eq!(m.fs.file("/etc/resolv.conf").is_ok(), granted);
            assert_eq!(m.dial.is_some(), granted);
            for (kind, protocol) in [(0x80802, 17), (0x80801, 6)] {
                let fd = m.network(41, [2, kind, protocol, 0, 0, 0]);
                assert_eq!(fd.is_ok(), granted, "kind={kind} fd={fd:?}");
            }
        }).unwrap();
        fs.set_permissions_path(TOOL, InodePermissions(0o444)).unwrap();
        assert!(matches!(w.enter(&mut fs, |_| panic!("revoked child")), Err(WindowFailure::Revoked)));
    }
}

#[cfg(feature = "source-outcome")]
#[test]
fn helper_files_survive_wait_but_only_a_verified_target_can_replace_the_parent() {
    let (mut fs, mut window, _) = ready(false, true);
    window.enter(&mut fs, |app| {
        let m = &mut app.machine;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let mut r = Registers { rax: 57, ..Default::default() };
        let child = m.syscall(&mut r, [0; 6]).unwrap();
        r.rax = child;
        m.rotate(&mut r, false).unwrap();
        put(m, p, "./worker");
        assert_eq!(m.execve(&mut r, p, 0, 0), Ok(0));
        let q = m.vm.allocate(4096, 4096, 3).unwrap();
        let live = m.fs.test_blocks(17);
        put(m, q, "/home/new");
        let fd = m.files(2, [q, 66, 0o755, 0, 0, 0]).unwrap();
        assert_eq!(m.files(77, [fd, (1 << 20) + 1, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(91, [fd, 0o755, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
        r.rax = 231;
        assert_eq!(m.syscall(&mut r, [0; 6]), Ok(0));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), 1);
        assert_eq!(m.wait4([child, p + 256, 0, 0, 0, 0]), Ok(child));
        assert_eq!(live.get(), 17);
        assert!(!m.family.wait_outcome().to_string().contains(" next="));
        put(m, p, "/home/new");
        r.rax = 59;
        assert_eq!(m.dispatch(&mut r, [p, 0, 0, 0, 0, 0]), Some(Err(13)));
        assert_eq!(m.fs.block("/home/new").unwrap().bytes_read.get(), 0);
        assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), "/opt/player/player");
        let receipt = m.family.wait_outcome().to_string();
        assert!(receipt.ends_with(" next=1/1/13/13/4/2/2/0/0/0/0"), "{receipt}");
        assert!(!receipt.contains("/home"));
        put(m, p, GUEST);
        r.rax = 59;
        assert_eq!(m.dispatch(&mut r, [p, 0, 0, 0, 0, 0]), Some(Ok(0)));
        assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), GUEST);
    }).unwrap();
}
