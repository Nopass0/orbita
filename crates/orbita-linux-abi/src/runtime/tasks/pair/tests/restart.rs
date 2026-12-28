use super::*;

#[test]
fn getcpu_affinity_and_rseq_use_one_persistent_position_per_thread() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = desktop(&mut fs);
    for (tid, cpu) in [(1, 1u64), (2, 0)] {
        let at = p + 256 + 32 * tid;
        m.begin_parallel(|| panic!("do not re-probe on later turns"))
            .unwrap();
        assert_eq!((m.tid, m.local.cpu), (tid, cpu as u32));
        assert_eq!(m.rseq(at, 32, 0, SIG), Ok(0));
        assert_eq!(m.vm.word(at), Ok(cpu | cpu << 32));
        assert_eq!(m.vm.word(at + 20), Ok(cpu << 32));
        assert_eq!(m.scheduling(204, [tid, 8, p, 0, 0, 0]), Ok(8));
        assert_eq!(m.vm.word(p), Ok(3));
        assert_eq!(m.getcpu(p, p + 4), Ok(0));
        assert_eq!(m.vm.word(p), Ok(cpu));
        assert_eq!(m.pair_candidate(), Some(0));
        m.vm.put(at + 8, at + 128).unwrap();
        assert!(m.pair_candidate().is_none());
        m.vm.put(at + 8, 0).unwrap();
        m.rotate(&mut r, true).unwrap();
    }
    assert_eq!(m.pair_candidate(), Some(0));
    // Reject even a stale registration in the *other* slot. The
    // scheduler must not update a guest record speculatively.
    m.vm.put(p + 320, 1).unwrap();
    assert!(m.pair_candidate().is_none());
    assert_eq!(m.vm.word(p + 320), Ok(1));
    m.vm.put(p + 320, 0).unwrap();
    m.vm.protect(p, 4096, 1).unwrap();
    assert!(m.pair_candidate().is_none());
}

#[test]
fn fork_from_either_position_preserves_registration_and_drains_the_second_trap_first() {
    for first in [1, 2] {
        let mut fs = Store::new();
        let (mut m, mut r, p) = desktop(&mut fs);
        if first == 2 {
            m.rotate(&mut r, true).unwrap();
        }
        let cpu = m.local.cpu;
        m.rseq(p, 32, 0, SIG).unwrap();
        assert!(
            m.with_pair(&mut r, |worker, _, leader| {
                call(worker, if first == 2 { 57 } else { 186 }, [0; 3]);
                call(leader, if first == 1 { 57 } else { 186 }, [0; 3]);
                calls()
            })
            .unwrap()
        );
        let child = m.family.pid();
        assert!(child > 2 && m.local.rseq.is_some());
        assert_eq!((m.tid, r.rax, m.local.cpu), (child, 0, cpu));
        assert_eq!(m.vm.word(p), Ok(u64::from(cpu) * 0x1_0000_0001));
        assert!(m.pair_candidate().is_none());
        m.exit = Some(0);
        m.rotate(&mut r, false).unwrap();
        assert_eq!((m.tid, r.rax, m.local.cpu), (first, child, cpu));
        assert_eq!(m.tasks.pending[0].regs.rax, 3 - first);
        assert_eq!(m.tasks.pending[0].tid, 3 - first);
    }
}

#[test]
fn a_vfork_peer_excludes_the_remaining_threads_until_detach() {
    for flags in [0x4111, 0x4011] {
        let mut fs = Store::new();
        let (mut m, r, _) = desktop(&mut fs);
        m.fork_process(&r, [flags, 0, 0, 0, 0, 0]).unwrap();
        // Keep the vfork wait behind two ordinary ready frames to
        // exercise both sharing and the explicit CLONE_VFORK contract.
        let wait = m.tasks.wait.take().unwrap();
        m.family.rotate = false;
        m.thread(&r, [0x10100, r.rsp - 128, 0, 0, 0, 0]).unwrap();
        m.tasks.pending[1].wait = Some(wait);
        assert!(m.pair_candidate().is_none());
    }
}

fn stopped_sequences(m: &mut Machine<'_>, r: &mut Registers, p: u64) -> u64 {
    let cs = p + 512;
    let code = p + 4096;
    let abort = code + 80;
    for at in [p + 256, p + 320] {
        m.rseq(at, 32, 0, SIG).unwrap();
        m.rotate(r, true).unwrap();
    }
    assert_eq!(m.pair_candidate(), Some(0));
    for (address, value) in [
        (p + 264, cs),
        (p + 328, cs),
        (cs + 8, code),
        (cs + 16, 32),
        (cs + 24, abort),
    ] {
        m.vm.put(address, value).unwrap();
    }
    m.vm.write(abort - 4, &SIG.to_le_bytes()).unwrap();
    m.vm.protect(code, 4096, 5).unwrap();
    r.rip = code + 4;
    m.tasks.pending[0].regs.rip = code + 8;
    abort
}

#[test]
fn both_timer_stops_abort_their_own_interrupted_sequences() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = desktop(&mut fs);
    let abort = stopped_sequences(&mut m, &mut r, p);
    m.finish_pair(&mut r, 0, 2, Stop::Timer, Stop::Timer)
        .unwrap();
    assert_eq!(
        (m.tid, r.rip, m.tasks.pending[0].regs.rip),
        (1, abort, abort)
    );
    for at in [p + 264, p + 328] {
        assert_eq!(m.vm.word(at), Ok(0));
    }
}

#[test]
fn rseq_is_resolved_before_a_mapping_change_and_never_read_again_afterward() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = desktop(&mut fs);
    let abort = stopped_sequences(&mut m, &mut r, p);
    m.vm.put(p + 264, 0).unwrap();
    call(&mut r, 10, [p, 4096, 0]);
    m.finish_pair(&mut r, 0, 2, Stop::Syscall, Stop::Timer)
        .unwrap();
    assert_eq!((r.rax, m.tasks.pending[0].regs.rip), (0, abort));
    assert_eq!(m.vm.word(p + 328), Err(14));
    m.vm.protect(p, 4096, 3).unwrap();
    assert_eq!(m.vm.word(p + 328), Ok(0));
}

#[test]
fn a_single_timer_after_the_last_worker_exit_still_preempts_the_leader() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = desktop(&mut fs);
    let abort = stopped_sequences(&mut m, &mut r, p);
    m.tasks.pending.clear();
    m.rotate(&mut r, true).unwrap();
    assert_eq!((r.rip, m.local.cpu), (abort, 1));
    let at = p + 256;
    assert_eq!(m.vm.word(at + 8), Ok(0));
    m.vm.write(at + 16, &3u32.to_le_bytes()).unwrap();
    m.vm.write(at + 28, &42u32.to_le_bytes()).unwrap();
    assert_eq!(m.rseq(at, 32, 1, SIG), Ok(0));
    assert_eq!(m.vm.word(at), Ok(0xffff_ffff_0000_0000));
    assert_eq!(m.vm.word(at + 20), Ok(0));
    assert_eq!(m.u32_at(at + 16), Ok(3));
    assert_eq!(m.u32_at(at + 28), Ok(42));
}

#[test]
fn a_masked_signal_follows_the_worker_through_its_captured_exec() {
    let mut fs = Store::new();
    fs.insert("/bin/program", sample());
    let (mut m, mut r, p) = desktop(&mut fs);
    let bit = 1 << 9;
    m.vm.write(p, b"/bin/program\0").unwrap();
    m.vm.put(p + 32, bit).unwrap();
    m.rotate(&mut r, true).unwrap();
    r.rax = 14;
    assert_eq!(m.signal_call(&mut r, [0, p + 32, 0, 8, 0, 0]), Ok(0));
    m.rseq(p + 320, 32, 0, SIG).unwrap();
    m.rotate(&mut r, true).unwrap();
    assert!(
        m.with_pair(&mut r, |worker, _, leader| {
            call(leader, 234, [1, 2, 10]);
            call(worker, 59, [p, 0, 0]);
            calls()
        })
        .unwrap()
    );
    assert_eq!((m.tid, m.local.cpu, m.local.ready_signals()), (1, 1, 0));
    assert!(m.local.rseq.is_none() && !m.tasks.has_siblings());
    let new = m.vm.allocate(4096, 4096, 3).unwrap();
    r.rax = 127;
    assert_eq!(m.signal_call(&mut r, [new, 8, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(new), Ok(bit));
    r.rax = 14;
    assert_eq!(m.signal_call(&mut r, [1, new, new + 8, 8, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(new + 8), Ok(bit));
    assert_eq!(m.local.ready_signals(), bit);
}

#[test]
fn captured_fork_applies_only_the_advice_already_dispatched() {
    for first in [1, 2] {
        let mut fs = Store::new();
        let (mut m, mut r, _) = desktop(&mut fs);
        let p = m.mmap([0, 4096, 3, 0x22, 0, 0]).unwrap();
        m.vm.put(p, 17).unwrap();
        if first == 2 {
            m.rotate(&mut r, true).unwrap();
        }
        assert!(
            m.with_pair(&mut r, |worker, _, leader| {
                call(worker, 28, [p, 4096, 10]);
                call(leader, 57, [0; 3]);
                calls()
            })
            .unwrap()
        );
        assert!(m.family.pid() > 2);
        assert_eq!(m.vm.word(p), if first == 1 { Ok(17) } else { Err(14) });
        m.exit = Some(0);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), 1);
        assert_eq!(m.vm.word(p), Ok(17));
        let later = m.vm.fork(2).unwrap();
        assert_eq!(later.word(p), Err(14));
    }
}
