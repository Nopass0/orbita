use super::super::{Machine, Registers, Store, SIGCHLD};
use super::Proof;
use crate::prelude::*;

fn snapshot(m: &Machine<'_>) -> (u32, u32, Vec<String>) {
    let (children, threads, rows) = m.family.child_proof.snapshot();
    (children, threads, rows.map(|row| row.to_string()).collect())
}

#[test]
fn status_precedes_wait_and_distinguishes_exit_139_from_a_real_fault() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let id = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), id);
    m.family.active.execed = true;
    r.rax = 231;
    assert_eq!(m.syscall(&mut r, [139, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(snapshot(&m), (0, 0, vec![]));
    m.rotate(&mut r, false).unwrap();
    let initial = snapshot(&m);
    assert_eq!(initial.0, 1);
    assert_eq!(initial.2, ["exec=1 kept=1 code=139 signal=0 threads=0"]);
    assert_eq!(m.waitid([1, id, p, 4 | 0x1000000, 0, 0]), Ok(0));
    assert_eq!(m.wait4([id, 1, 0, 0, 0, 0]), Err(14));
    assert_eq!(m.wait4([id, p, 0, 0, 0, 0]), Ok(id));
    assert_eq!(m.vm.word(p), Ok(139 << 8));
    assert_eq!(snapshot(&m), initial);
    let child = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert!(m.retire_faulted_child(&mut r).unwrap());
    assert_eq!(snapshot(&m).2, [
        "exec=1 kept=1 code=139 signal=0 threads=0",
        "exec=0 kept=1 code=0 signal=11 threads=0",
    ]);
    assert_eq!(m.wait4([child, p, 0, 0, 0, 0]), Ok(child));
    assert_eq!(m.vm.word(p), Ok(11));
}

#[test]
fn auto_reaping_does_not_hide_a_grandchild_and_preserves_echild() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let parent = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    m.vm.put(p, 1).unwrap(); // SIG_IGN in the parent of the nested process.
    r.rax = 13;
    assert_eq!(m.syscall(&mut r, [SIGCHLD, p, 0, 8, 0, 0]), Ok(0));
    let child = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!((m.family.pid(), m.family.parent()), (child, parent));
    m.exit_thread(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(snapshot(&m).2, ["exec=0 kept=0 code=0 signal=0 threads=0"]);
    assert!(!m.family.zombies.contains_key(&child));
    if m.family.pid() == 1 {
        m.rotate(&mut r, true).unwrap();
    }
    assert_eq!(m.family.pid(), parent);
    assert_eq!(m.wait4([child, 0, 1, 0, 0, 0]), Err(10));
    m.exit_thread(255);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(snapshot(&m).2, [
        "exec=0 kept=0 code=0 signal=0 threads=0",
        "exec=0 kept=1 code=255 signal=0 threads=0",
    ]);
}

#[test]
fn a_nonfinal_thread_is_never_a_process_record() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    let mut r = Registers::default();
    let id = m.thread(&r, [0x391f00, p + 8192, p, p, p + 128, 0]).unwrap();
    assert_eq!(m.futex([p, 128, id, 0, 0, 0]), Ok(0));
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, id);
    r.rax = 60;
    assert_eq!(m.syscall(&mut r, [17, 0, 0, 0, 0, 0]), Ok(0));
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, 1);
    assert_eq!(snapshot(&m), (0, 1, vec![]));
    m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    m.terminate_signal(64);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(snapshot(&m).2, ["exec=0 kept=1 code=0 signal=64 threads=1"]);
    m.exit_thread(0);
    assert_eq!(m.exit, Some(0));
    assert_eq!(snapshot(&m).0, 1);
}

#[test]
fn retained_prefix_is_fixed_and_totals_saturate() {
    let mut proof = Proof::default();
    assert_eq!(core::mem::size_of::<Proof>(), 264);
    for code in 0..40 {
        proof.thread();
        proof.child(code << 8, false, true);
    }
    {
        let (children, threads, mut rows) = proof.snapshot();
        assert_eq!((children, threads, rows.len()), (40, 40, 32));
        assert_eq!(rows.next().unwrap().to_string(), "exec=0 kept=1 code=0 signal=0 threads=1");
        assert_eq!(rows.last().unwrap().to_string(), "exec=0 kept=1 code=31 signal=0 threads=32");
    }
    proof.children = u32::MAX;
    proof.threads = u32::MAX;
    proof.thread();
    proof.child(11, true, false);
    let (children, threads, rows) = proof.snapshot();
    assert_eq!((children, threads, rows.len()), (u32::MAX, u32::MAX, 32));
}
