//! The x86-64 guest TLS register is independent of the two processes'
//! shared filesystem context and temporary shared address space.
use super::super::{FS, FS_VFORK, FS_VFORK_TLS, Machine, Registers, SETTLS, SIGCHLD, Store};
use crate::image::tests::sample;

#[test]
fn both_abis_restore_parent_registers_and_return_the_shared_cwd_and_mask() {
    for clone3 in [false, true] {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        let mut r = Registers {
            rax: if clone3 { 435 } else { 56 },
            fs_base: p,
            rsp: p + 4096,
            ..Default::default()
        };
        m.vm.put(p, 0x1234).unwrap();
        m.vm.put(p + 128, 0x5678).unwrap();
        m.vm.write(p + 256, b"/tmp\0").unwrap();
        let args = if clone3 {
            for (index, value) in [
                (0, FS_VFORK_TLS & !255),
                (4, SIGCHLD),
                (5, p + 4096),
                (6, 4096),
                (7, p + 128),
            ] {
                m.vm.put(p + 512 + 8 * index, value).unwrap();
            }
            [p + 512, 88, 0, 0, 0, 0]
        } else {
            [FS_VFORK_TLS, p + 8192, 0, 0, p + 128, 0]
        };
        let child = m.syscall(&mut r, args).unwrap();
        r.rax = child;
        m.rotate(&mut r, false).unwrap();
        assert_eq!(
            (m.family.pid(), r.rax, r.fs_base, r.rsp),
            (child, 0, p + 128, p + 8192)
        );
        assert_eq!(m.vm.word(r.fs_base), Ok(0x5678));
        assert_eq!(m.files(80, [p + 256, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(95, [0o007, 0, 0, 0, 0, 0]), Ok(0o022));
        m.vm.put(r.fs_base, 0x9abc).unwrap();
        // The parent cannot resume on a timer while the child owns
        // the shared image.
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.family.pid(), r.fs_base), (child, p + 128));
        m.exit = Some(24);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(
            (m.family.pid(), r.rax, r.fs_base, r.rsp),
            (1, child, p, p + 4096)
        );
        assert_eq!(m.vm.word(p), Ok(0x1234));
        assert_eq!(m.vm.word(p + 128), Ok(0x9abc));
        assert_eq!(m.cwd, "/tmp");
        assert_eq!(m.family.mode(0o666), 0o660);
        assert_eq!(m.wait4([child, p + 768, 0, 0, 0, 0]), Ok(child));
        assert_eq!(m.vm.word(p + 768), Ok(24 << 8));
    }
}

#[test]
fn failed_exec_keeps_parent_blocked_and_successful_exec_releases_only_memory() {
    let mut store = Store::new();
    store.insert("/bin/helper", sample());
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let mut r = Registers {
        fs_base: p + 256,
        ..Default::default()
    };
    let child = m
        .fork_process(&r, [FS_VFORK_TLS, p + 4096, 0, 0, p + 512, 0])
        .unwrap();
    r.rax = child;
    m.rotate(&mut r, false).unwrap();
    m.vm.write(p, b"/missing\0").unwrap();
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(2));
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.family.pid(), r.fs_base), (child, p + 512));
    m.vm.write(p, b"/bin/helper\0").unwrap();
    assert_eq!(m.execve(&mut r, p, 0, 0), Ok(0));
    assert_eq!(r.fs_base, 0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!((m.family.pid(), r.rax, r.fs_base), (1, child, p + 256));
    assert_eq!(m.files(95, [0o077, 0, 0, 0, 0, 0]), Ok(0o022));
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.family.pid(), r.fs_base), (child, 0));
    assert_eq!(m.family.mode(0o666), 0o600);
}

#[test]
fn invalid_tls_and_unsupported_sharing_publish_nothing() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    for tls in [1, p + 4095, u64::MAX] {
        assert_eq!(
            m.fork_process(&r, [FS_VFORK_TLS, p + 4096, 0, 0, tls, 0]),
            Err(14)
        );
    }
    for flags in [
        FS_VFORK_TLS | 0x400,
        FS | SETTLS | SIGCHLD,
        FS_VFORK | 0x1000,
    ] {
        assert_eq!(m.fork_process(&r, [flags, p + 4096, 0, 0, p, 0]), Err(22));
    }
    assert_eq!(
        (m.family.next, m.family.active.fs_group, m.family.count()),
        (1, None, 0)
    );
}

#[test]
fn plain_shared_vfork_inherits_the_base_and_explicit_null_clears_it() {
    for (flags, clear) in [(FS_VFORK, false), (FS_VFORK_TLS, true)] {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let mut r = Registers {
            fs_base: p,
            ..Default::default()
        };
        let child = m.fork_process(&r, [flags, p + 4096, 0, 0, 0, 0]).unwrap();
        r.rax = child;
        m.rotate(&mut r, false).unwrap();
        assert_eq!(r.fs_base, if clear { 0 } else { p });
        m.exit = Some(0);
        m.rotate(&mut r, false).unwrap();
        assert_eq!((r.rax, r.fs_base), (child, p));
    }
}
