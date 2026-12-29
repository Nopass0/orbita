//! Reuse only the validated, active disk source. Exercise real admission,
//! descriptor gates, process switching, exec commit and rollback.
use super::*;
use crate::{
    image::command::INTERPRETER,
    store::desktop::file::{TEST_ROOT, tests::{Synthetic, disk::checked, mounted}},
};
use alloc::sync::Arc;
use core::sync::atomic::Ordering::Relaxed;

#[cfg(feature = "source-reuse")]
mod reuse;
#[cfg(feature = "source-reuse-stats")]
mod stats;

const PROGRAM: &str = "/usr/bin/selected";
const PROC: &str = "/proc/self/exe";

fn start<'a>(fs: &'a mut Store, file: &Arc<Synthetic>, path: &str) -> (Machine<'a>, Registers) {
    let mut m = Machine::new(fs, false);
    let regs = checked(file.clone()).enter(&mut m, &[path.into()], &[]).unwrap();
    assert!(m.fs.pending.selected.is_some() && m.vm.has_primary());
    (m, regs)
}

fn put(m: &mut Machine<'_>, p: u64, name: &str) {
    m.vm.write(p, name.as_bytes()).unwrap();
    m.vm.write(p + name.len() as u64, &[0]).unwrap();
}

#[test]
fn active_file_exec_is_bounded_and_never_grants_generic_code_or_mmap() {
    let file = Synthetic::new(1 << 20);
    let mut fs = mounted(PROGRAM, file.clone());
    let (mut m, mut r) = start(&mut fs, &file, PROGRAM);
    for name in [PROC, PROGRAM, PROC] {
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        put(&mut m, p, name);
        let keep = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        let close = m.files(2, [p, 0x8_0000, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.fs.code_file(PROGRAM, false).err(), Some(13));
        put(&mut m, p + 64, "decoy");
        m.vm.put(p + 128, p + 64).unwrap();
        let before = file.totals().1;
        assert_eq!(m.execve(&mut r, p, p + 128, 0), Ok(0));
        let bytes = file.totals().1 - before;
        assert!(bytes > 0 && bytes < 65536);
        assert_eq!(m.fs.resolve(PROC).unwrap(), PROGRAM);
        assert_eq!(&m.fs.file("/proc/self/cmdline").unwrap()[..], b"decoy\0");
        let q = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(m.files(17, [close, q, 4, 50432, 0, 0]), Err(9));
        assert_eq!(m.files(17, [keep, q, 4, 50432, 0, 0]), Ok(4));
        assert!(m.mmap([0, 4096, 5, 2, keep, 0]).is_err());
        assert_eq!(m.files(3, [keep, 0, 0, 0, 0, 0]), Ok(0));
    }
}

#[test]
fn foreign_names_indirect_execution_and_incomplete_plans_cannot_select_the_file() {
    let file = Synthetic::new(1 << 20);
    let mut fs = mounted(PROGRAM, file.clone());
    let (mut m, mut r) = start(&mut fs, &file, PROGRAM);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.fs.links.insert("/tmp/alias".into(), PROGRAM.into());
    m.fs.insert("/tmp/script", b"#!/usr/bin/selected\n".to_vec());
    m.fs.modes.insert("/tmp/script".into(), 0o555);
    let before = file.totals();
    for path in [
        "/tmp/alias", "/proc/self//exe", "/usr/bin/../bin/selected", "/usr/bin/other",
        "/tmp/script", "/opt/selected/selected", "/programs/selected",
    ] {
        put(&mut m, p, path);
        assert!(m.execve(&mut r, p, 0, 0).is_err(), "{path}");
    }
    put(&mut m, p, PROC);
    m.fs.links.insert(PROC.into(), "/tmp/alias".into());
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    m.fs.links.insert(PROC.into(), PROGRAM.into());
    for mode in [0o777, 0o444] {
        m.fs.modes.insert(PROGRAM.into(), mode);
        assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    }
    m.fs.modes.insert(PROGRAM.into(), 0o555);
    m.fs.pending.selected = None;
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    assert_eq!(file.totals(), before);
}

#[test]
fn ownership_cannot_be_borrowed_from_another_process_or_stopped_root() {
    let file = Synthetic::new(1 << 20);
    let other = Synthetic::new(1 << 20);
    let mut fs = mounted(PROGRAM, file.clone());
    let mut fs2 = mounted(PROGRAM, other.clone());
    let (mut m, mut r) = start(&mut fs, &file, PROGRAM);
    let (mut alt, _) = start(&mut fs2, &other, PROGRAM);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let q = alt.vm.allocate(4096, 4096, 3).unwrap();
    put(&mut m, p, PROC);
    put(&mut alt, q, PROC);
    let before = (file.totals(), other.totals());
    mem::swap(&mut m.vm, &mut alt.vm);
    assert_eq!(m.execve(&mut r, q, 0, 0), Err(13));
    mem::swap(&mut m.vm, &mut alt.vm);
    mem::swap(&mut m.fs.pending.files, &mut alt.fs.pending.files);
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    mem::swap(&mut m.fs.pending.files, &mut alt.fs.pending.files);
    mem::swap(&mut m.fs.pending.owner, &mut alt.fs.pending.owner);
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    mem::swap(&mut m.fs.pending.owner, &mut alt.fs.pending.owner);
    TEST_ROOT.set(Some(8192));
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    TEST_ROOT.set(Some(4096));
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
    assert_eq!((file.totals(), other.totals()), before);
}

#[test]
fn spawn_exec_and_waitid_restore_the_parent_image_and_command_line() {
    let file = Synthetic::new(1 << 20);
    let mut fs = mounted(PROGRAM, file.clone());
    let (mut m, mut r) = start(&mut fs, &file, PROGRAM);
    let parent = m.family.pid();
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    m.vm.put(p, VM | VFORK | (1 << 32)).unwrap();
    m.vm.put(p + 32, SIGCHLD).unwrap();
    m.vm.put(p + 40, p + 4096).unwrap();
    m.vm.put(p + 48, 4096).unwrap();
    put(&mut m, p + 128, PROC);
    let cmd = m.fs.file("/proc/self/cmdline").unwrap();
    let id = m.clone3(&r, p, 88).unwrap();
    r.rax = id;
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), id);
    assert_eq!(m.execve(&mut r, p + 128, 0, 0), Ok(0));
    assert_eq!(m.family.pid(), id);
    assert_eq!(m.fs.resolve(PROC).unwrap(), PROGRAM);
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), parent);
    assert_eq!(m.vm.string(p + 128).unwrap(), PROC);
    assert_eq!(m.fs.file("/proc/self/cmdline").unwrap(), cmd);
    assert_eq!(m.waitid([1, id, p + 512, 4, 0, 0]), Ok(0));
    assert_eq!(m.execve(&mut r, p + 128, 0, 0), Ok(0));
}

#[test]
fn failure_after_exchange_restores_memory_proc_state_and_descriptors() {
    let file = Synthetic::new(1 << 20);
    let mut fs = mounted(PROGRAM, file.clone());
    let (mut m, mut r) = start(&mut fs, &file, PROGRAM);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    put(&mut m, p, PROC);
    m.vm.write(p + 128, b"previous").unwrap();
    let close = m.files(2, [p, 0x8_0000, 0, 0, 0, 0]).unwrap();
    let before = (r.rip, r.rsp, m.fs.file("/proc/self/cmdline").unwrap(), file.totals().1);
    let loader = m.fs.files.remove(INTERPRETER).unwrap();
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(8));
    assert!(file.totals().1 > before.3);
    assert_eq!((r.rip, r.rsp), (before.0, before.1));
    assert_eq!(m.fs.resolve(PROC).unwrap(), PROGRAM);
    assert_eq!(m.fs.file("/proc/self/cmdline").unwrap(), before.2);
    assert_eq!(m.vm.read(p + 128, 8).unwrap(), b"previous");
    assert_eq!(m.files(17, [close, p + 512, 4, 50432, 0, 0]), Ok(4));
    m.fs.files.insert(INTERPRETER.into(), loader);
    assert_eq!(m.execve(&mut r, p, 0, 0), Ok(0));
}

#[test]
fn lost_owner_during_installation_cannot_publish_or_retry() {
    let file = Synthetic::new(1 << 20);
    let mut fs = mounted(PROGRAM, file.clone());
    let (mut m, mut r) = start(&mut fs, &file, PROGRAM);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    put(&mut m, p, PROC);
    let before = (r.rip, r.rsp);
    file.switch.store(file.totals().0 + 1, Relaxed);
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(8));
    assert_eq!((r.rip, r.rsp), before);
    assert_eq!(m.vm.string(p).unwrap(), PROC);
    TEST_ROOT.set(Some(4096));
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
}

#[cfg(feature = "source-resources")]
#[test]
fn selected_opt_main_needs_current_resource_access_and_exact_volume_owner() {
    use crate::store::desktop::file::resources::{Access, Plan};
    use orbita_fs::{BlockSize, FsCapabilities, InodePermissions, MemoryVolume, VolumeId};
    const MAIN: &str = "/programs/player";
    const APP: &str = "/opt/player/player";
    const DIR: &str = "/programs/.player.files";
    const CONFIG: &str = "/programs/.player.files/launcher.conf";
    for revoked in [false, true] {
        let file = Synthetic::new(1 << 20);
        let mut volume = MemoryVolume::new(
            VolumeId(7), BlockSize(4096), 1024,
            FsCapabilities { block_size: BlockSize(4096), features: &[] },
        );
        // selected_source binds the actual desktop owner before considering a program.
        volume.create_dir_all("/home/user").unwrap();
        volume.create_dir_all(DIR).unwrap();
        volume.install_source(MAIN, 1 << 20, file.clone()).unwrap();
        volume.install_source(CONFIG, 1024, Synthetic::new(1024)).unwrap();
        for (key, mode) in [(MAIN, 0o555), (DIR, 0o555), (CONFIG, 0o444)] {
            volume.set_owner_path(key, 0, 0).unwrap();
            volume.set_permissions_path(key, InodePermissions(mode)).unwrap();
        }
        let inputs = vec![("launcher.conf".into(), volume.file_source(CONFIG).unwrap())];
        let plan = Plan::new(&mut volume, 1000, MAIN, inputs).unwrap();
        // OrbitaFS wraps the input in a checked, version-specific descriptor.
        // Mount and admit that very same descriptor, as the kernel does.
        let version = volume.file_source(MAIN).unwrap();
        let mut fs = mounted(APP, version.clone());
        plan.install(&mut fs).unwrap();
        if revoked {
            volume.set_permissions_path(MAIN, InodePermissions(0o444)).unwrap();
        }
        let mut m = Machine::new(&mut fs, false);
        let mut r = checked(version).enter(&mut m, &[APP.into()], &[]).unwrap();
        assert!(m.fs.pending.selected.is_some() && m.vm.has_primary());
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        put(&mut m, p, PROC);
        let before = file.totals();
        assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
        m.resource_access = Some(Access::Volume(&volume));
        if revoked {
            assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
            assert_eq!(file.totals(), before);
        } else {
            assert_eq!(m.execve(&mut r, p, 0, 0), Ok(0));
            assert_eq!(m.fs.resolve(PROC).unwrap(), APP);
        }
    }
}

#[test]
fn nested_spawn_reexecutes_only_the_child_and_returns_a_reapable_status() {
    let file = Synthetic::new(1 << 20);
    let mut fs = mounted(PROGRAM, file.clone());
    let (mut m, mut r) = start(&mut fs, &file, PROGRAM);
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    let first = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
    r.rax = first;
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), first);
    m.vm.put(p, VM | VFORK | (1 << 32)).unwrap();
    m.vm.put(p + 32, SIGCHLD).unwrap();
    m.vm.put(p + 40, p + 4096).unwrap();
    m.vm.put(p + 48, 4096).unwrap();
    put(&mut m, p + 128, PROC);
    let child = m.clone3(&r, p, 88).unwrap();
    r.rax = child;
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), child);
    r.rax = 59;
    assert_eq!(m.dispatch(&mut r, [p + 128, 0, 0, 0, 0, 0]), Some(Ok(0)));
    assert_eq!(m.family.pid(), child);
    assert!(m.family.active.execed);
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.vm.word(p), Ok(0));
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), first);
    assert!(!m.family.active.execed);
    assert_eq!(m.vm.string(p + 128).unwrap(), PROC);
    assert_eq!(m.waitid([1, child, p + 512, 4, 0, 0]), Ok(0));
    assert_eq!(m.waitid([1, child, p + 512, 4, 0, 0]), Err(10));
}

#[test]
fn syscall_filter_precedes_reexec_and_survives_success() {
    for nr in [59u32, 39] {
        let file = Synthetic::new(1 << 20);
        let mut fs = mounted(PROGRAM, file.clone());
        let (mut m, mut r) = start(&mut fs, &file, PROGRAM);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        put(&mut m, p + 128, PROC);
        // Deny just one number with errno 91. Allow all other calls.
        let mut raw = Vec::<u8>::new();
        for (op, no, k) in [
            (0x20u16, 0, 0), (0x15, 1, nr),
            (6, 0, 0x0005_005b), (6, 0, 0x7fff_0000),
        ] {
            raw.extend(op.to_le_bytes());
            raw.extend([0, no]);
            raw.extend(k.to_le_bytes());
        }
        m.vm.put(p, 4).unwrap();
        m.vm.put(p + 8, p + 16).unwrap();
        m.vm.write(p + 16, &raw).unwrap();
        r.rax = 157;
        assert_eq!(m.dispatch(&mut r, [38, 1, 0, 0, 0, 0]), Some(Ok(0)));
        r.rax = 317;
        assert_eq!(m.dispatch(&mut r, [1, 0, p, 0, 0, 0]), Some(Ok(0)));
        let before = file.totals();
        r.rax = 59;
        let outcome = m.dispatch(&mut r, [p + 128, 0, 0, 0, 0, 0]);
        if nr == 59 {
            assert_eq!(outcome, Some(Err(91)));
            assert_eq!(file.totals(), before);
        } else {
            assert_eq!(outcome, Some(Ok(0)));
            r.rax = 39;
            assert_eq!(m.dispatch(&mut r, [0; 6]), Some(Err(91)));
            assert!(m.local.no_new_privs);
        }
    }
}
