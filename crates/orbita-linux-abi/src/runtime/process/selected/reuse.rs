//! Exercise the same stopped-family miss path as a hardware read or fetch.
use super::*;
use crate::store::desktop::file::tests::disk::checked_regions;

const PAGE: u64 = 4096;

fn activate<'a>(fs: &'a mut Store, file: &Arc<Synthetic>) -> (Machine<'a>, Registers) {
    let mut m = Machine::new(fs, false);
    let r = checked_regions(file.clone(), 0x2000)
        .enter(&mut m, &[PROGRAM.into()], &[])
        .unwrap();
    let base = m.vm.primary_range().unwrap().start;
    assert!(m.vm.fault_primary(base + PAGE, 20));
    assert!(m.vm.fault_primary(base + 2 * PAGE, 4));
    m.vm.write(base + 0x5100, b"X").unwrap();
    (m, r)
}

fn replace(m: &mut Machine<'_>, r: &mut Registers, flags: u64) -> u64 {
    let p = m.vm.allocate(8192, PAGE, 3).unwrap();
    put(m, p, PROC);
    let child = m.fork_process(r, [flags, p + 8192, 0, 0, 0, 0]).unwrap();
    r.rax = child;
    m.rotate(r, false).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(m.execve(r, p, 0, 0), Ok(0));
    let base = m.vm.primary_range().unwrap().start;
    assert_eq!(m.vm.read(base + 0x5100, 1).unwrap(), [5]);
    assert!(!m.vm.executable_at(base + PAGE));
    base
}

fn fault(m: &mut Machine<'_>, address: u64, error: u64) -> bool {
    m.vm.fault_primary_from(address, error, m.family.parked_memory())
}

#[test]
fn reexec_aliases_clean_rx_and_ro_only_and_detaches_on_write() {
    for flags in [SIGCHLD, VM | VFORK | SIGCHLD] {
        let file = Synthetic::new(1 << 20);
        let mut fs = mounted(PROGRAM, file.clone());
        let (mut m, mut r) = activate(&mut fs, &file);
        let original = m.vm.primary_range().unwrap().start;
        let base = replace(&mut m, &mut r, flags);
        let before = file.totals();
        assert!(!fault(&mut m, base + 2 * PAGE, 20));
        assert!(!fault(&mut m, base + PAGE, 6));
        assert!(fault(&mut m, base + PAGE, 20));
        assert!(fault(&mut m, base + 2 * PAGE, 4));
        assert_eq!(file.totals(), before);
        assert!(m.vm.executable_at(base + PAGE));
        assert!(!m.vm.executable_at(base + 2 * PAGE));
        for page in [1, 2] {
            let at = base + page * PAGE;
            assert_eq!(m.vm.read(at, 1).unwrap(), [page as u8 + 1]);
            assert!(m.vm.write(at, b"X").is_err());
            m.vm.protect(at, PAGE, 3).unwrap();
            m.vm.write(at, b"Y").unwrap();
        }
        m.exit = Some(0);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), 1);
        assert_eq!(m.vm.read(original + PAGE, 1).unwrap(), [2]);
        assert_eq!(m.vm.read(original + 2 * PAGE, 1).unwrap(), [3]);
        assert_eq!(m.vm.read(original + 0x5100, 1).unwrap(), b"X");
    }
}

#[test]
fn a_parent_edit_is_never_visible_in_the_replacement_image() {
    let file = Synthetic::new(1 << 20);
    let mut fs = mounted(PROGRAM, file.clone());
    let (mut m, mut r) = activate(&mut fs, &file);
    let original = m.vm.primary_range().unwrap().start + PAGE;
    m.vm.protect(original, PAGE, 3).unwrap();
    m.vm.write(original, b"X").unwrap();
    m.vm.protect(original, PAGE, 5).unwrap();
    let base = replace(&mut m, &mut r, SIGCHLD);
    let before = file.totals();
    assert!(fault(&mut m, base + PAGE, 20));
    assert!(file.totals().1 > before.1);
    assert_eq!(m.vm.read(base + PAGE, 1).unwrap(), [2]);
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.vm.read(original, 1).unwrap(), b"X");
}

#[test]
fn a_new_selection_of_the_same_source_has_no_alias_to_the_first_session() {
    let file = Synthetic::new(1 << 20);
    let mut fs = mounted(PROGRAM, file.clone());
    let (mut first, _) = activate(&mut fs, &file);
    let peer = first.vm.fork(1).unwrap();
    let mut second = mounted(PROGRAM, file.clone());
    let mut m = Machine::new(&mut second, false);
    let mut r = checked_regions(file.clone(), 0x2000)
        .enter(&mut m, &[PROGRAM.into()], &[])
        .unwrap();
    let at = m.vm.primary_range().unwrap().start + 2 * PAGE;
    let before = file.totals();
    assert!(m.vm.fault_primary_from(at, 4, core::iter::once(&peer)));
    assert!(file.totals().1 > before.1);
    let p = first.vm.allocate(PAGE, PAGE, 3).unwrap();
    put(&mut first, p, PROC);
    mem::swap(&mut m.vm, &mut first.vm);
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(13));
}

#[test]
fn revoked_owner_or_length_disallows_even_clean_aliases() {
    for revoke in [false, true] {
        let file = Synthetic::new(1 << 20);
        let mut fs = mounted(PROGRAM, file.clone());
        let (mut m, mut r) = activate(&mut fs, &file);
        let base = replace(&mut m, &mut r, SIGCHLD);
        let before = file.totals();
        if revoke {
            TEST_ROOT.set(Some(8192));
        } else {
            file.len.store((1 << 20) + 1, Relaxed);
        }
        assert!(!fault(&mut m, base + PAGE, 20));
        assert!(!m.vm.executable_at(base + PAGE));
        TEST_ROOT.set(Some(4096));
        file.len.store(1 << 20, Relaxed);
        assert!(!fault(&mut m, base + PAGE, 20));
        assert_eq!(file.totals(), before);
    }
}

#[test]
fn unselected_disk_mapping_follows_ordinary_fault_path_even_with_the_same_fork_reader() {
    use crate::kernel::PrimaryFault;
    let file = Synthetic::new(1 << 20);
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    // A valid anonymous command mapping has no selected-main capability.
    // A fork still inherits the exact same Reader, before either process
    // has populated its first full RX page.
    let spans = [
        (0, 2 * PAGE, 5, 64, 64..8192),
        (2 * PAGE, PAGE, 1, 0, 8192..12288),
        (3 * PAGE, PAGE, 3, 0, 12288..16384),
    ];
    let base =
        m.vm.map_desktop_file(4 * PAGE, file.clone(), spans.into_iter())
            .unwrap();
    assert!(m.fs.pending.selected.is_none());
    let pid = m.fork_process(&regs, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
    regs.rax = pid;
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), pid);
    assert_eq!(m.primary_fault(base + PAGE, 20), PrimaryFault::Resolved);
    m.rotate(&mut regs, true).unwrap();
    assert_eq!(m.family.pid(), 1);
    let before = file.totals();
    assert_eq!(m.primary_fault(base + PAGE, 20), PrimaryFault::Resolved);
    assert_eq!(file.totals(), (before.0 + 1, before.1 + 4096));
    assert_eq!(m.vm.read(base + PAGE, 1).unwrap(), [2]);
}
