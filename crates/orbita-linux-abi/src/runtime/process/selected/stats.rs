//! End-to-end accounting at Machine::primary_fault, including a rejected
//! instruction fetch, a failed exec, a two-page R group and a reaped child.
use super::*;
use crate::{kernel::PrimaryFault, store::desktop::file::tests::disk::checked_regions};

#[test]
fn selected_main_receipt_distinguishes_root_and_child_and_only_successful_publications() {
    let file = Synthetic::new(1 << 20);
    let mut fs = mounted(PROGRAM, file.clone());
    let mut m = Machine::new(&mut fs, false);
    let mut r = checked_regions(file.clone(), 0x2000)
        .enter(&mut m, &[PROGRAM.into()], &[])
        .unwrap();
    let base = m.vm.primary_range().unwrap().start;
    assert_eq!(m.primary_fault(base + 8192, 20), PrimaryFault::Denied);
    assert_eq!(m.primary_fault(base + 4096, 20), PrimaryFault::Resolved);
    assert_eq!(m.primary_fault(base + 8192, 4), PrimaryFault::Resolved);
    assert_eq!(
        m.reuse.to_string(),
        "root_exec=0 child_exec=0 root_rx=1 root_ro=2 child_rx=0 child_ro=0 root_rx_shared=0 root_ro_shared=0 child_rx_shared=0 child_ro_shared=0"
    );

    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    put(&mut m, p, PROC);
    let child = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
    r.rax = child;
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), child);
    let loader = m.fs.files.remove(INTERPRETER).unwrap();
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(8));
    m.fs.files.insert(INTERPRETER.into(), loader);
    assert_eq!(m.execve(&mut r, p, 0, 0), Ok(0));
    let base = m.vm.primary_range().unwrap().start;
    let before = file.totals();
    assert_eq!(m.primary_fault(base + 4096, 20), PrimaryFault::Resolved);
    assert_eq!(m.primary_fault(base + 8192, 4), PrimaryFault::Resolved);
    let suffix = if cfg!(feature = "source-reuse") {
        assert_eq!(file.totals(), before);
        "child_rx=0 child_ro=0 root_rx_shared=0 root_ro_shared=0 child_rx_shared=1 child_ro_shared=2"
    } else {
        assert_eq!(file.totals(), (before.0 + 2, before.1 + 3 * 4096));
        "child_rx=1 child_ro=2 root_rx_shared=0 root_ro_shared=0 child_rx_shared=0 child_ro_shared=0"
    };
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.wait4([child, 0, 0, 0, 0, 0]), Ok(child));
    assert_eq!(
        m.reuse.to_string(),
        format!("root_exec=0 child_exec=1 root_rx=1 root_ro=2 {suffix}")
    );

    assert_eq!(m.execve(&mut r, p, 0, 0), Ok(0));
    let base = m.vm.primary_range().unwrap().start;
    m.vm.resolve_primary(base + 4096, 20).unwrap();
    assert_eq!(
        m.reuse.to_string(),
        format!("root_exec=1 child_exec=1 root_rx=1 root_ro=2 {suffix}")
    );
}
