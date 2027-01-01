use super::*;
use crate::{image::tests::sample, prelude::*, store::Store};
use bpf::{ALLOW, ERRNO, KILL_PROCESS};

type Insn = (u16, u8, u8, u32);
const SET: [u64; 6] = [38, 1, 0, 0, 0, 0];
const GET: [u64; 6] = [21, 0, 0, 0, 0, 0];

fn encode(code: &[Insn]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &(op, yes, no, k) in code {
        bytes.extend(op.to_le_bytes());
        bytes.extend([yes, no]);
        bytes.extend(k.to_le_bytes());
    }
    bytes
}

fn decision(offset: u32, value: u32, action: u32) -> Vec<u8> {
    encode(&[
        (0x20, 0, 0, offset),
        (0x15, 0, 1, value),
        (6, 0, 0, action),
        (6, 0, 0, ALLOW),
    ])
}

fn call(m: &mut Machine, nr: u64, args: [u64; 6]) -> Result<u64> {
    let mut regs = Registers {
        rax: nr,
        rip: 0x1234_1234_ffff,
        ..Default::default()
    };
    m.dispatch(&mut regs, args).expect("must not park")
}

fn descriptor(m: &mut Machine, at: u64, raw: &[u8]) {
    m.vm.write(at, &(raw.len() as u16 / 8).to_le_bytes())
        .unwrap();
    m.vm.write(at + 2, &[0x33; 6]).unwrap();
    m.vm.put(at + 8, at + 16).unwrap();
    m.vm.write(at + 16, raw).unwrap();
}

fn install(m: &mut Machine, at: u64, raw: &[u8], sync: bool) -> Result<u64> {
    descriptor(m, at, raw);
    call(m, 317, [1, u64::from(sync), at, 0, 0, 0])
}

#[test]
fn exact_data_layout_includes_rip_architecture_and_both_halves_of_all_arguments() {
    let nr = 0xabc0_1234_0000_ffff;
    let rip = 0xaabb_ccdd_eeff_0011;
    let args = core::array::from_fn(|i| 0xded0_1212_1234_0001 + i as u64 * 0x100000001);
    let fields = [
        0xffffu32,
        0xc000_003e,
        0xeeff_0011,
        0xaabb_ccdd,
        0x1234_0001,
        0xded0_1212,
        0x1234_0002,
        0xded0_1213,
        0x1234_0003,
        0xded0_1214,
        0x1234_0004,
        0xded0_1215,
        0x1234_0005,
        0xded0_1216,
        0x1234_0006,
        0xded0_1217,
    ];
    for (i, v) in fields.into_iter().enumerate() {
        for (expected, other) in [(v, Action::Error(91)), (v ^ 1, Action::Allow)] {
            let bytes = decision(i as u32 * 4, expected, ERRNO + 91);
            let code = Program::parse(&bytes).unwrap();
            assert_eq!(code.evaluate(nr, rip, &args), other, "word {i}");
        }
    }
}

#[test]
fn unsigned_operations_and_both_branch_offsets_are_checked() {
    let yes = (6, 0, 0, ALLOW);
    let no = (6, 0, 0, KILL_PROCESS);
    let program = [
        (0x80, 0, 0, 0), // sizeof(seccomp_data) = 64
        (0x15, 1, 0, 64),
        no,
        (0, 0, 0, u32::MAX),
        (0x04, 0, 0, 3), // 2
        (0x14, 0, 0, 4), // -2
        (0x54, 0, 0, 0xff),
        (0x44, 0, 0, 1),
        (0xa4, 0, 0, 0xfe),
        (0x64, 0, 0, 31),
        (0x25, 1, 0, 0x7fff_ffff),
        no,
        (0x35, 1, 0, 0x8000_0000),
        no,
        (0x74, 0, 0, 31),
        (0x45, 0, 1, 2),
        no,
        (0x45, 1, 0, 1),
        no,
        (0x05, 0, 0, 1),
        no,
        yes,
    ];
    let code = Program::parse(&encode(&program)).unwrap();
    assert_eq!(code.evaluate(0, 0, &[0; 6]), Action::Allow);
}

#[test]
fn reject_unknown_operations_unreachable_invalid_tails_bad_offsets_and_bad_actions() {
    let yes = (6, 0, 0, ALLOW);
    for bad in [
        (0x20, 0, 0, 1),
        (0x20, 0, 0, 64),
        (0x25, 0, 1, 1),
        (0x15, 1, 0, 0),
        (0x45, 255, 0, 0),
        (0x05, 0, 0, 1),
        (0x05, 0, 0, u32::MAX),
        (0x64, 0, 0, 32),
        (0x74, 0, 0, u32::MAX),
        (0x16, 0, 0, ALLOW),
        (0x106, 0, 0, ALLOW),
        (0x06, 0, 0, 0x7ff0_0000),
        (0x06, 0, 0, ERRNO),
        (0x06, 0, 0, ERRNO + 4096),
        (0x06, 0, 0, ALLOW + 1),
        (0x06, 0, 0, 0x7fc0_0000),
        (0xff, 0, 0, 0),
    ] {
        for raw in [encode(&[bad, yes]), encode(&[yes, bad, yes])] {
            assert!(matches!(Program::parse(&raw), Err(22)), "{bad:?}");
        }
    }
    for raw in [
        vec![],
        vec![0; 7],
        vec![0; 8],
        vec![0; 9],
        encode(&[yes; 4097]),
    ] {
        assert!(matches!(Program::parse(&raw), Err(22)));
    }
}

#[test]
fn descriptors_are_checked_before_attachment_and_never_borrowed() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    m.clock_origin = Some(42);
    assert!(m.linux_labels().is_some());
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let block = decision(0, 39, ERRNO + 13);
    assert_eq!(call(&mut m, 157, GET), Ok(0));
    assert_eq!(call(&mut m, 157, [22, 1, p, 0, 0, 0]), Err(22));
    assert_eq!(call(&mut m, 317, [0; 6]), Err(22));
    assert_eq!(install(&mut m, p, &block, false), Err(13));
    assert_eq!(call(&mut m, 157, SET), Ok(0));
    for flags in [2, 4, 8, 16, 0x8000_0000, 1 << 32] {
        assert_eq!(call(&mut m, 317, [1, flags, p, 0, 0, 0]), Err(22));
    }
    for address in [0, u64::MAX, p + 4096 - 15] {
        assert_eq!(call(&mut m, 317, [1, 1, address, 0, 0, 0]), Err(14));
    }
    for bad in [0u16, 4097, 65535] {
        m.vm.write(p, &bad.to_le_bytes()).unwrap();
        assert_eq!(call(&mut m, 317, [1, 1, p, 0, 0, 0]), Err(22));
    }
    descriptor(&mut m, p, &block);
    for address in [0, u64::MAX, p + 4096 - 31] {
        m.vm.put(p + 8, address).unwrap();
        assert_eq!(call(&mut m, 157, [22, 2, p, 0, 0, 0]), Err(14));
    }
    assert_eq!(call(&mut m, 157, GET), Ok(0));
    assert!(m.linux_labels().is_some());
    descriptor(&mut m, p, &block);
    assert_eq!(call(&mut m, 157, [22, 2, p, 0, 0, 0]), Ok(0));
    m.vm.write(p, &[0; 64]).unwrap();
    m.vm.release(p, 4096).unwrap();
    assert_eq!(call(&mut m, 157, GET), Ok(2));
    assert!(m.linux_labels().is_none());
    assert_eq!(call(&mut m, 39, [0; 6]), Err(13));
    assert_eq!(call(&mut m, 186, [0; 6]), Ok(1));
}

#[test]
fn eventfd2_filter_observes_the_full_flags_register_before_int_conversion() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    call(&mut m, 157, SET).unwrap();
    // Reject args[1] when its high word is 1, regardless of the low word.
    install(&mut m, p, &decision(28, 1, ERRNO + 13), false).unwrap();
    assert_eq!(call(&mut m, 290, [0, 1 << 32, 0, 0, 0, 0]), Err(13));
    let fd = call(&mut m, 290, [0, 0x800, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, 72, [fd, 3, 0, 0, 0, 0]), Ok(0x802));
}

#[test]
fn action_queries_only_report_supported_actions() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap() + 4092;
    for value in [
        ALLOW,
        KILL_PROCESS,
        ERRNO,
        0,
        0x30000,
        0x7ff0_0000,
        0x7fc0_0000,
        u32::MAX,
    ] {
        m.vm.write(p, &value.to_le_bytes()).unwrap();
        let expected = if matches!(
            value,
            ALLOW | KILL_PROCESS | ERRNO | bpf::TRAP | bpf::KILL_THREAD
        ) {
            Ok(0)
        } else {
            Err(95)
        };
        assert_eq!(call(&mut m, 317, [2, 0, p, 0, 0, 0]), expected);
    }
    assert_eq!(call(&mut m, 317, [2, 0, p + 1, 0, 0, 0]), Err(14));
    assert_eq!(call(&mut m, 317, [2, 1, p, 0, 0, 0]), Err(22));
    assert_eq!(call(&mut m, 157, GET), Ok(0));
}

#[test]
fn limits_bound_both_evaluation_work_and_chain_drop_depth() {
    let short = encode(&[(6, 0, 0, ALLOW)]);
    let mut chain = Filters::default();
    for _ in 0..MAX_CHAIN {
        chain = chain.append(&short).unwrap();
    }
    assert!(matches!(chain.append(&short), Err(12)));
    let big = encode(&[(6, 0, 0, ALLOW); 4096]);
    let mut other = Filters::default();
    for _ in 0..7 {
        other = other.append(&big).unwrap();
    }
    assert!(matches!(other.append(&big), Err(12)));
    let exact = encode(&[(6, 0, 0, ALLOW); 4096 - 7 * 4]);
    let full = other.append(&exact).unwrap();
    assert!(full.extends(&other));
    assert!(!other.extends(&full));
    assert!(!other.extends(&chain));
}

#[test]
fn newest_errno_wins_without_revoking_an_earlier_denial_or_a_kill() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    assert_eq!(call(&mut m, 157, SET), Ok(0));
    for (action, expected) in [(ERRNO + 9, 9), (ALLOW, 9), (ERRNO + 4095, 4095)] {
        install(&mut m, p, &decision(0, 39, action), false).unwrap();
        assert_eq!(call(&mut m, 39, [0; 6]), Err(expected));
    }
    assert_eq!(
        install(&mut m, p, &encode(&[(6, 0, 0, 0x7ff0_0000)]), true),
        Err(22)
    );
    assert_eq!(call(&mut m, 39, [0; 6]), Err(4095));
    for action in [KILL_PROCESS, ERRNO + 8, ALLOW] {
        install(&mut m, p, &decision(0, 39, action), false).unwrap();
    }
    assert_eq!(call(&mut m, 39, [0; 6]), Err(1));
    assert_eq!(m.exit, Some(159));
}

#[test]
fn denied_poll_does_not_advance_a_pending_display_request() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    m.start_display(&mut Vec::new()).unwrap();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    call(&mut m, 157, SET).unwrap();
    install(&mut m, p, &decision(0, 7, ERRNO + 13), false).unwrap();
    let address = b"\x01\0/run/user/1000/wayland-0\0";
    m.vm.write(p, address).unwrap();
    let fd = call(&mut m, 41, [1, 1, 0, 0, 0, 0]).unwrap();
    call(&mut m, 42, [fd, p, address.len() as u64, 0, 0, 0]).unwrap();

    // Queue wl_display.sync without running the dispatcher.
    m.vm.put(p, 1 | (12 << 48)).unwrap();
    m.vm.put(p + 8, 2).unwrap();
    assert_eq!(m.files(1, [fd, p, 12, 0, 0, 0]), Ok(12));
    m.vm.put(p, fd | (1 << 32)).unwrap();
    assert_eq!(call(&mut m, 7, [p, 1, 0, 0, 0, 0]), Err(13));
    assert_eq!(m.files(0, [fd, p + 64, 24, 0, 0, 0]), Err(11));
    assert_eq!(m.vm.word(p).unwrap() >> 48, 0);
    m.vm.write(p + 128, &[0; 16]).unwrap();
    assert_eq!(call(&mut m, 271, [p, 1, p + 128, 0, 0, 0]), Ok(1));
    assert_eq!(m.vm.word(p).unwrap() >> 48, 1);
    assert_eq!(m.files(0, [fd, p + 64, 24, 0, 0, 0]), Ok(24));
}

#[test]
fn denial_precedes_clock_write_retry_queue_and_missing_call_accounting() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    m.metrics = Some(Box::default());
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    call(&mut m, 157, SET).unwrap();
    for (nr, errno) in [(228, 13), (0, 11), (444, 38), (317, 5)] {
        install(&mut m, p, &decision(0, nr, ERRNO + errno), false).unwrap();
    }
    m.vm.write(p + 100, &[0xcc; 16]).unwrap();
    assert_eq!(call(&mut m, 228, [1, p + 100, 0, 0, 0, 0]), Err(13));
    assert_eq!(m.vm.read(p + 100, 16).unwrap(), [0xcc; 16]);
    call(&mut m, 22, [p + 200, 0, 0, 0, 0, 0]).unwrap();
    let fd = m.vm.word(p + 200).unwrap() & 0xffff_ffff;
    assert_eq!(call(&mut m, 0, [fd, p, 8, 0, 0, 0]), Err(11));
    assert_eq!(call(&mut m, 444, [0; 6]), Err(38));
    #[cfg(feature = "syscall-tail")]
    assert!(m.tail.policy.report().is_none());
    assert_eq!(call(&mut m, 317, [1, 0, u64::MAX, 0, 0, 0]), Err(5));
    let stats = m.metrics.as_ref().unwrap();
    assert_eq!((stats.deferred, stats.unsupported), (0, 0));
}

#[test]
fn fork_and_exec_preserve_the_callers_policy_and_kill_reports_sigsys() {
    let mut fs = Store::new();
    fs.insert("/bin/run", sample());
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    call(&mut m, 157, SET).unwrap();
    install(&mut m, p, &decision(0, 39, ERRNO + 7), false).unwrap();
    let child = call(&mut m, 57, [0; 6]).unwrap();
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(call(&mut m, 39, [0; 6]), Err(7));
    install(&mut m, p, &decision(0, 186, KILL_PROCESS), false).unwrap();
    m.vm.write(p, b"/bin/run\0").unwrap();
    assert_eq!(call(&mut m, 59, [p, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 157, GET), Ok(2));
    assert_eq!(call(&mut m, 39, [0; 6]), Err(7));
    assert_eq!(call(&mut m, 186, [0; 6]), Err(1));
    assert_eq!(m.exit, Some(159));
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.wait4([child, p + 128, 0, 0, 0, 0]), Ok(child));
    assert_eq!(m.vm.word(p + 128), Ok(SIGSYS));
    assert_eq!(call(&mut m, 39, [0; 6]), Err(7));
    assert_eq!(call(&mut m, 186, [0; 6]), Ok(1));
}

#[test]
fn tsync_updates_ancestors_and_unfiltered_siblings_and_later_clones_inherit() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    m.clock_origin = Some(47);
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let mut regs = Registers::default();
    let first = call(&mut m, 56, [0x10f00, p + 4096, 0, 0, 0, 0]).unwrap();
    call(&mut m, 157, SET).unwrap();
    let block = decision(0, 39, ERRNO + 2);
    assert_eq!(install(&mut m, p, &block, false), Ok(0));
    let second = call(&mut m, 56, [0x10f00, p + 8192, 0, 0, 0, 0]).unwrap();
    assert!(m.linux_labels().is_none());
    assert!(m.linux_labels_for(first).is_some());
    assert!(m.linux_labels_for(second).is_none());
    assert_eq!(install(&mut m, p, &block, false), Ok(0));
    assert_eq!(install(&mut m, p, &decision(0, 39, ERRNO + 3), true), Ok(0));
    let third = call(&mut m, 56, [0x10f00, p + 12288, 0, 0, 0, 0]).unwrap();
    for tid in [first, second, third, 1] {
        m.rotate(&mut regs, true).unwrap();
        assert_eq!(m.tid, tid);
        assert!(m.linux_labels().is_none());
        assert_eq!(call(&mut m, 157, GET), Ok(2));
        assert_eq!(call(&mut m, 157, [39, 0, 0, 0, 0, 0]), Ok(1));
        assert_eq!(call(&mut m, 39, [0; 6]), Err(3));
    }
}

#[test]
fn tsync_conflict_returns_the_tid_without_partially_changing_the_group() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(12288, 4096, 3).unwrap();
    let mut regs = Registers::default();
    let plain = call(&mut m, 56, [0x10f00, p + 4096, 0, 0, 0, 0]).unwrap();
    let separate = call(&mut m, 56, [0x10f00, p + 8192, 0, 0, 0, 0]).unwrap();
    let block = decision(0, 39, ERRNO + 2);
    call(&mut m, 157, SET).unwrap();
    assert_eq!(install(&mut m, p, &block, false), Ok(0));
    m.rotate(&mut regs, true).unwrap();
    m.rotate(&mut regs, true).unwrap();
    assert_eq!(m.tid, separate);
    call(&mut m, 157, SET).unwrap();
    assert_eq!(install(&mut m, p, &block, false), Ok(0));
    m.rotate(&mut regs, true).unwrap();
    assert_eq!(m.tid, 1);
    assert_eq!(
        install(&mut m, p, &decision(0, 39, ERRNO + 3), true),
        Ok(separate)
    );
    for (tid, expected) in [(plain, Ok(1)), (separate, Err(2)), (1, Err(2))] {
        m.rotate(&mut regs, true).unwrap();
        assert_eq!(m.tid, tid);
        assert_eq!(call(&mut m, 39, [0; 6]), expected);
        if tid == plain {
            assert_eq!(call(&mut m, 157, [39, 0, 0, 0, 0, 0]), Ok(0));
        }
    }
}

fn trap_rule(m: &mut Machine<'_>, p: u64, handler: u64) {
    call(m, 157, SET).unwrap();
    let act = p + 128;
    m.vm.put(act, handler).unwrap();
    m.vm.put(act + 8, 0x0400_0004).unwrap(); // SA_RESTORER | SA_SIGINFO
    m.vm.put(act + 16, p + 640).unwrap();
    m.vm.put(act + 24, 0).unwrap();
    call(m, 13, [SIGSYS, act, 0, 8, 0, 0]).unwrap();
    for action in [bpf::TRAP | 17, bpf::TRAP | 0xff43, ERRNO + 4] {
        install(m, p, &decision(0, 228, action), false).unwrap();
    }
}

fn blocked_clock(m: &mut Machine<'_>, p: u64, rsp: u64) -> Registers {
    let mut r = Registers {
        rip: p + 768,
        rsp,
        rax: 228,
        rdi: 1,
        rsi: p + 256,
        ..Default::default()
    };
    m.vm.write(r.rsi, &[0xcc; 16]).unwrap();
    let args = [r.rdi, r.rsi, 0, 0, 0, 0];
    assert_eq!(m.dispatch(&mut r, args), Some(Err(38)));
    assert_eq!(m.vm.read(r.rsi, 16).unwrap(), [0xcc; 16]);
    r.rax = (-38i64) as u64; // scheduling return slot before signal dispatch
    m.deliver(&mut r).unwrap();
    r
}

#[test]
fn synchronous_sigsys_has_the_real_ucontext_and_preserves_a_queued_signal() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    trap_rule(&mut m, p, p + 512);
    assert!(m.local.queue(1 << (SIGSYS - 1)));
    let mut r = blocked_clock(&mut m, p, p + 16384);
    assert_eq!(m.exit, None);
    assert_eq!((r.rip, r.rdi, r.rax), (p + 512, SIGSYS, 0));
    let info = m.vm.read(r.rsi, 128).unwrap();
    assert_eq!(info[..4], 31u32.to_le_bytes());
    assert_eq!(info[4..8], 0xff43u32.to_le_bytes());
    assert_eq!(info[8..12], 1u32.to_le_bytes());
    assert_eq!(info[12..16], [0; 4]);
    assert_eq!(info[16..24], (p + 768).to_le_bytes());
    assert_eq!(info[24..28], 228u32.to_le_bytes());
    assert_eq!(info[28..32], 0xc000_003eu32.to_le_bytes());
    assert_eq!(info[32..], [0; 96]);
    let gregs = r.rdx + 40;
    assert_eq!(m.vm.word(gregs + 13 * 8), Ok(228));
    assert_eq!(m.vm.word(gregs + 16 * 8), Ok(p + 768));
    assert_eq!(m.vm.word(gregs + 8 * 8), Ok(1));
    assert_eq!(m.vm.word(gregs + 9 * 8), Ok(p + 256));
    m.vm.put(gregs + 13 * 8, (-13i64) as u64).unwrap();
    r.rsp += 8;
    r.rax = 15;
    assert_eq!(m.dispatch(&mut r, [0; 6]), Some(Ok((-13i64) as u64)));
    assert_eq!((r.rax, r.rip, r.rsp), ((-13i64) as u64, p + 768, p + 16384));
    assert_eq!(m.local.ready_signals(), 1 << (SIGSYS - 1));
    m.deliver(&mut r).unwrap();
    assert_eq!(r.rdi, SIGSYS);
    assert_eq!(m.vm.read(r.rsi + 8, 4).unwrap(), [0; 4]);
}

#[test]
fn ignored_masked_and_bad_stack_traps_never_resume_the_call() {
    for (mode, expected) in [(0, 159), (1, 159), (2, 159), (3, 139)] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(16384, 4096, 3).unwrap();
        trap_rule(&mut m, p, if mode <= 1 { mode } else { p + 512 });
        if mode == 2 {
            m.vm.put(p + 384, 1 << (SIGSYS - 1)).unwrap();
            call(&mut m, 14, [0, p + 384, 0, 8, 0, 0]).unwrap();
        }
        let sp = if mode == 3 { 64 } else { p + 16384 };
        blocked_clock(&mut m, p, sp);
        assert_eq!(m.exit, Some(expected));
    }
}

#[test]
fn kill_thread_ends_only_the_current_thread_and_kill_process_has_higher_priority() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    let mut r = Registers::default();
    call(&mut m, 157, SET).unwrap();
    install(&mut m, p, &decision(0, 186, bpf::KILL_THREAD), false).unwrap();
    install(&mut m, p, &decision(0, 186, bpf::TRAP), false).unwrap();
    let sibling = call(&mut m, 56, [0x10f00, p + 8192, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, 186, [0; 6]), Err(1));
    assert_eq!(m.exit, None);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, sibling);
    assert!(!m.tasks.has_siblings());
    install(&mut m, p, &decision(0, 186, KILL_PROCESS), false).unwrap();
    call(&mut m, 56, [0x10f00, p + 4096, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, 186, [0; 6]), Err(1));
    assert_eq!(m.exit, Some(159));
}
