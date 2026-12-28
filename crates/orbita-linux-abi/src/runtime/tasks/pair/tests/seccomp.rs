use super::*;

fn filter(m: &mut Machine<'_>, p: u64, nr: u32) {
    let mut raw = vec![];
    for (op, yes, no, k) in [
        (0x20u16, 0, 0, 0),
        (0x15, 0, 1, nr),
        (6, 0, 0, 0x0005_000d),
        (6, 0, 0, 0x7fff_0000),
    ] {
        raw.extend(op.to_le_bytes());
        raw.extend([yes, no]);
        raw.extend(k.to_le_bytes());
    }
    m.vm.put(p, 4).unwrap();
    m.vm.put(p + 8, p + 16).unwrap();
    m.vm.write(p + 16, &raw).unwrap();
    let mut prctl = Registers {
        rax: 157,
        ..Default::default()
    };
    assert_eq!(m.dispatch(&mut prctl, [38, 1, 0, 0, 0, 0]), Some(Ok(0)));
}

#[test]
fn tsync_first_stop_filters_the_other_captured_call_in_both_orders() {
    for first in [1, 2] {
        let mut fs = Store::new();
        let (mut m, mut r, p) = desktop(&mut fs);
        if first == 2 {
            m.rotate(&mut r, true).unwrap();
        }
        filter(&mut m, p, 186);
        assert!(
            m.with_pair(&mut r, |worker, local, leader| {
                assert_eq!(local, Linux::new(1, 2, 47));
                let (setter, peer) = if first == 1 {
                    (leader, worker)
                } else {
                    (worker, leader)
                };
                call(setter, 317, [1, 1, p]);
                call(peer, 186, [0; 3]);
                calls()
            })
            .unwrap()
        );
        for (tid, answer) in [(first, 0), (3 - first, (-13i64) as u64)] {
            assert_eq!((m.tid, r.rax), (tid, answer));
            assert!(m.linux_labels().is_none());
            assert!(m.pair_candidate().is_none());
            m.rotate(&mut r, true).unwrap();
        }
    }
}

#[test]
fn a_filter_in_a_pending_thread_alone_closes_the_two_cpu_path() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = desktop(&mut fs);
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, 2);
    filter(&mut m, p, 186);
    let mut install = Registers {
        rax: 317,
        ..Default::default()
    };
    assert_eq!(m.dispatch(&mut install, [1, 0, p, 0, 0, 0]), Some(Ok(0)));
    assert!(m.linux_labels().is_none());
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, 1);
    assert!(m.linux_labels().is_some());
    assert!(m.linux_labels_for(2).is_none());
    assert!(
        !m.with_pair(&mut r, |_, _, _| panic!("filtered peer ran"))
            .unwrap()
    );
}

#[test]
fn tsync_applies_to_an_existing_pipe_read_retry_before_data_is_consumed() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = desktop(&mut fs);
    m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
    let pipe = m.vm.word(p).unwrap();
    let fd = pipe & u64::from(u32::MAX);
    let args = [fd, p + 16, 1, 0, 0, 0];
    call(&mut r, 0, [fd, p + 16, 1]);
    assert_eq!(m.dispatch(&mut r, args), None);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, 2);
    filter(&mut m, p + 256, 0);
    let mut install = Registers {
        rax: 317,
        ..Default::default()
    };
    assert_eq!(
        m.dispatch(&mut install, [1, 1, p + 256, 0, 0, 0]),
        Some(Ok(0))
    );
    assert_eq!(m.events.write((pipe >> 32) as i32, b"x", 1), Ok(1));
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, 1);
    assert!(m.tasks.take_io_retry());
    assert_eq!(m.dispatch(&mut r, args), Some(Err(13)));
    assert_eq!(m.vm.read(p + 16, 1).unwrap(), [0]);
    assert_eq!(m.events.read(&mut m.vm, fd as i32, p + 16, 1), Ok(1));
    assert_eq!(m.vm.read(p + 16, 1).unwrap(), b"x");
}

#[test]
fn paired_tsync_traps_the_other_saved_call_without_consuming_an_exec() {
    for first in [1, 2] {
        let mut fs = Store::new();
        let (mut m, mut r, p) = desktop(&mut fs);
        if first == 2 {
            m.rotate(&mut r, true).unwrap();
        }
        filter(&mut m, p, 59);
        m.vm.write(p + 36, &0x0003_00a5u32.to_le_bytes()).unwrap();
        m.vm.put(p + 256, p + 512).unwrap();
        m.vm.put(p + 264, 0x0400_0004).unwrap();
        m.vm.put(p + 272, p + 640).unwrap();
        let mut act = Registers {
            rax: 13,
            ..Default::default()
        };
        assert_eq!(m.dispatch(&mut act, [31, p + 256, 0, 8, 0, 0]), Some(Ok(0)));
        assert!(
            m.with_pair(&mut r, |worker, _, leader| {
                let (setter, peer) = if first == 1 {
                    (leader, worker)
                } else {
                    (worker, leader)
                };
                call(setter, 317, [1, 1, p]);
                call(peer, 59, [u64::MAX, 0, 0]);
                peer.rip = p + 768;
                calls()
            })
            .unwrap()
        );
        assert_eq!((m.tid, r.rax), (first, 0));
        assert!(m.local.seccomp_trap.is_none());
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.tid, 3 - first);
        assert!(m.local.seccomp_trap.is_some());
        m.deliver(&mut r).unwrap();
        assert_eq!(m.exit, None);
        assert_eq!((r.rip, r.rdi), (p + 512, 31));
        assert_eq!(m.vm.read(r.rsi + 4, 4).unwrap(), 0xa5u32.to_le_bytes());
        assert_eq!(m.vm.read(r.rsi + 24, 4).unwrap(), 59u32.to_le_bytes());
        assert_eq!(m.vm.word(r.rdx + 40 + 13 * 8), Ok(59));
        assert!(m.tasks.exists(first));
        assert!(m.linux_labels().is_none());
    }
}

#[test]
fn paired_tsync_fault_cannot_change_the_other_call_or_its_no_new_privs() {
    for first in [1, 2] {
        let mut fs = Store::new();
        let (mut m, mut r, p) = desktop(&mut fs);
        if first == 2 {
            m.rotate(&mut r, true).unwrap();
        }
        filter(&mut m, p, 186);
        // The compact header and its first instruction are readable.
        // The rest of the requested program crosses the last mapped page.
        m.vm.put(p + 8, p + 16384 - 8).unwrap();
        assert!(
            m.with_pair(&mut r, |worker, _, leader| {
                let (setter, peer) = if first == 1 {
                    (leader, worker)
                } else {
                    (worker, leader)
                };
                call(setter, 317, [1, 1, p]);
                call(peer, 186, [0; 3]);
                calls()
            })
            .unwrap()
        );
        assert_eq!((m.tid, r.rax), (first, (-14i64) as u64));
        assert!(!m.local.filters.active());
        assert!(m.local.no_new_privs);
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, r.rax), (3 - first, 3 - first));
        assert!(!m.local.filters.active());
        assert!(!m.local.no_new_privs);
        assert!(m.linux_labels().is_some());
    }
}
