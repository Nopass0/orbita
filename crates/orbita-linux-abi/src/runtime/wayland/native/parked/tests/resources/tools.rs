//! Exercise the same disk gate, stopped desktop, descriptor and atomic
//! process switch as a bound child. No unchecked image constructor.
use super::*;
use crate::runtime::console::linked::SourceMain;
use crate::store::desktop::file::resources::tools::Queued;
use orbita_compat::native::{Action, Console, Host, image};

const TOOL: &str = "/programs/.player.tools/worker";
const GUEST: &str = "/opt/player/worker";
const READER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"), "/../../scripts/fixtures/source-command/desktop-reader.orbimg.hex"
));

struct Buffer([u8; 4096]);

impl Host for Buffer {
    fn read(&self, at: u64, len: usize) -> Option<&[u8]> { self.0.get(at as usize..)?.get(..len) }
    fn write(&mut self, at: u64, bytes: &[u8]) -> bool {
        self.0[at as usize..][..bytes.len()].copy_from_slice(bytes);
        true
    }
    fn random(&mut self, _: &mut [u8]) -> bool { panic!() }
    fn nanos(&self) -> u64 { panic!() }
    fn unix(&self) -> Option<u64> { panic!() }
}

fn checked(file: Arc<dyn FileSource>) -> SourceMain {
    let reader: Vec<u8> = READER.lines().flat_map(|line| {
        (0..line.len()).step_by(2).map(move |i| u8::from_str_radix(&line[i..i + 2], 16).unwrap())
    }).collect();
    let mut console = Console::new(&image::read(&reader).unwrap(), 41, 1000, 1000);
    console.bind_desktop_disk(file).unwrap();
    let mut host = Buffer([0; 4096]);
    for (nr, at, n) in [(0, 0, 16), (0, 0, 48), (0, 0, 12 * 56), (17, 0x4300, 720),
                        (17, 0x1000, 28), (17, 0x1200, 3293)] {
        assert_eq!(console.desktop_disk_read(&mut host, nr, [0, 0, n, at, 0, 0]), Action::Resume(n));
    }
    let mut response = Vec::from(*b"ORBRNG\x01\x01");
    for word in [
        0x304u32, 12, 3, 0x104, 0, 0, 0x1000, 0x1000, 5,
        0x1000, 0x1000, 0x3000, 0x3000, 4,
        0x5100, 0x4100, 0x1f00, 0x8000, 6,
    ] {
        response.extend_from_slice(&word.to_le_bytes());
    }
    host.0[..response.len()].copy_from_slice(&response);
    let n = response.len() as u64;
    assert_eq!(console.linux(&mut host, 1, [1, 0, n, 0, 0, 0]), Action::Resume(n));
    assert_eq!(console.linux(&mut host, 60, [0; 6]), Action::Exit(0));
    let (image, _) = console.desktop_disk_launch(0).unwrap();
    SourceMain::from_disk(&image).unwrap()
}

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
