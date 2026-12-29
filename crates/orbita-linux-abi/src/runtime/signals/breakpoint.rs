//! Equivalent of a process with a SA_SIGINFO user breakpoint handler.
use super::*;
use crate::store::Store;

const TRAP: u64 = 5;
const BIT: u64 = 1 << (TRAP - 1);
const GREGS: u64 = 40;

fn prepare(m: &mut Machine, flags: u64) -> (u64, Registers) {
    let p = m.vm.allocate(0x8000, 4096, 3).unwrap();
    let mut r = Registers {
        rsp: p + 0x8000,
        rip: p + 0x401,
        rdi: 123,
        rcx: 0x1234,
        r11: 0xabcd,
        rflags: 0x602,
        ..Default::default()
    };
    r.fpu[160..416].fill(0x67);
    if flags & ONSTACK != 0 {
        m.vm.put(p, p + 0x1000).unwrap();
        m.vm.put(p + 16, 0x2000).unwrap();
        r.rax = 131;
        m.signal_call(&mut r, [p, 0, 0, 0, 0, 0]).unwrap();
    }
    m.vm.put(p, p + 0x200).unwrap();
    m.vm.put(p + 8, flags | 4).unwrap();
    m.vm.put(p + 16, p + 0x210).unwrap();
    m.vm.put(p + 24, 1 << 13).unwrap();
    r.rax = 13;
    m.signal_call(&mut r, [TRAP, p, 0, 8, 0, 0]).unwrap();
    // A synchronous trap must never dispatch the interrupted RAX as exit_group.
    r.rax = 231;
    (p, r)
}

fn restore(m: &mut Machine, r: &mut Registers) -> Result<u64> {
    r.rsp += 8;
    r.rax = 15;
    m.signal_call(r, [0; 6])
}

#[test]
fn cpu_rip_and_registers_roundtrip_on_normal_and_alternate_stacks() {
    for flags in [0, ONSTACK] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let (p, mut r) = prepare(&mut m, flags);
        m.local.mask = 1;
        let original = r;
        m.breakpoint(&mut r);
        assert_eq!(m.exit, None);
        assert_eq!((r.rdi, r.rip, r.rax, r.rflags), (TRAP, p + 0x200, 0, 0x202));
        assert_eq!(r.rsp % 16, 8);
        assert_eq!((p + 0x1000..p + 0x3000).contains(&r.rsp), flags != 0);
        assert_eq!(m.vm.word(r.rsp).unwrap(), p + 0x210);
        let mut expected = [0u8; 128];
        expected[0] = 5;
        expected[8] = 128;
        assert_eq!(m.vm.read(r.rsi, 128).unwrap(), expected);
        let context = r.rdx + GREGS;
        for (index, value) in [(13, 231), (16, original.rip), (19, 0), (20, 3)] {
            assert_eq!(m.vm.word(context + 8 * index).unwrap(), value);
        }
        assert_eq!(m.local.mask, 1 | BIT | (1 << 13));
        assert_eq!(restore(&mut m, &mut r), Ok(231));
        assert_eq!(
            (r.rsp, r.rip, r.rflags),
            (original.rsp, original.rip, original.rflags)
        );
        assert_eq!((r.rdi, r.rcx, r.r11), (123, 0x1234, 0xabcd));
        assert_eq!(&r.fpu[160..416], &original.fpu[160..416]);
        assert_eq!(m.local.mask, 1);
        assert!(m.local.frames.is_empty());
        assert_eq!(restore(&mut m, &mut r), Err(14));
    }
}

#[test]
fn synchronous_trap_precedes_queued_sigtrap_and_keeps_its_sender() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let (_, mut r) = prepare(&mut m, 0);
    m.local.record_sender(BIT, 701);
    m.local.queue(BIT);
    m.breakpoint(&mut r);
    assert_eq!(m.vm.word(r.rsi + 8).unwrap(), 128);
    assert_eq!(m.local.ready_signals(), 0);
    assert_eq!(restore(&mut m, &mut r), Ok(231));
    assert_eq!(m.local.ready_signals(), BIT);
    m.deliver(&mut r).unwrap();
    assert_eq!(r.rdi, TRAP);
    assert_eq!(m.vm.word(r.rsi + 8).unwrap(), 0);
    assert_eq!(m.vm.word(r.rsi + 16).unwrap() as u32, 701);
    assert_eq!(m.vm.word(r.rdx + GREGS + 20 * 8).unwrap(), 0);
    assert_eq!(restore(&mut m, &mut r), Ok(231));
    assert_eq!(m.local.ready_signals(), 0);
}

#[test]
fn default_ignored_or_blocked_synchronous_trap_terminates_the_process() {
    for case in 0..3 {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let (_, mut r) = prepare(&mut m, 0);
        if case == 2 {
            m.local.mask = BIT;
        } else {
            m.dispositions[4].handler = case;
        }
        let interrupted = r.rip;
        m.breakpoint(&mut r);
        assert_eq!(m.exit, Some(133));
        assert!(m.local.frames.is_empty());
        assert_eq!((r.rip, r.rax), (interrupted, 231));
    }
}

#[test]
fn invalid_frame_handler_or_restorer_cannot_resume_the_trap() {
    for case in 0..3 {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let (_, mut r) = prepare(&mut m, RESET);
        match case {
            0 => r.rsp = 32,
            1 => m.dispositions[4].handler = 2,
            _ => m.dispositions[4].restorer = 0,
        }
        let interrupted = r.rip;
        m.breakpoint(&mut r);
        assert_eq!(m.exit, Some(139));
        assert!(m.local.frames.is_empty());
        assert_eq!((r.rip, r.rax, m.local.mask), (interrupted, 231, 0));
    }
}

#[test]
fn one_shot_action_resets_and_sigreturn_rejects_an_invalid_edited_pc() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let (p, mut r) = prepare(&mut m, RESET | NODEFER);
    m.breakpoint(&mut r);
    assert_eq!(m.local.mask & BIT, 0);
    assert_eq!(m.dispositions[4].handler, 0);
    let saved_pc = r.rdx + GREGS + 16 * 8;
    m.vm.put(saved_pc, u64::MAX).unwrap();
    assert_eq!(restore(&mut m, &mut r), Err(14));
    assert_eq!(r.rip, p + 0x200);
    assert_eq!(m.local.frames.len(), 1);
    m.vm.put(saved_pc, p + 0x450).unwrap();
    assert_eq!(m.signal_call(&mut r, [0; 6]), Ok(231));
    assert_eq!(r.rip, p + 0x450);
    m.breakpoint(&mut r);
    assert_eq!(m.exit, Some(133));
}

#[test]
fn child_wait_status_reports_five_without_stopping_the_parent() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let (p, mut r) = prepare(&mut m, 0);
    let child = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), child);
    m.local.mask = BIT;
    m.breakpoint(&mut r);
    assert_eq!(m.exit, Some(133));
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.exit, None);
    assert_eq!(m.waitid([1, child, p, 4 | 0x1000000, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 8), Ok(2));
    assert_eq!(m.vm.word(p + 24), Ok(TRAP));
    assert_eq!(m.wait4([child, p + 128, 0, 0, 0, 0]), Ok(child));
    assert_eq!(m.vm.word(p + 128), Ok(TRAP));
    m.breakpoint(&mut r);
    assert_eq!((m.exit, r.rdi), (None, TRAP));
}

#[cfg(feature = "syscall-tail")]
#[test]
fn first_trap_freezes_only_group_call_classes_before_crash_handling() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let (p, mut r) = prepare(&mut m, NODEFER);
    m.metrics = Some(Box::default());
    m.local.set_name(b"private");
    m.record_call(21, Some(2));
    m.record_call(3, None);
    m.breakpoint(&mut r);
    let snapshot = &m.metrics.as_ref().unwrap().breakpoints.origin;
    assert_eq!(snapshot, "role=Main sigtrap=Handler/Unblocked calls M21/2 M3 errors M21/2");
    let original = snapshot.clone();
    m.record_call(101, Some(38));
    assert_eq!(m.queue_info(1, 7, TRAP, p + 512), Err(3));
    assert_eq!(m.metrics.as_ref().unwrap().breakpoints.queued_self, 0);
    assert_eq!(m.queue_info(1, 1, TRAP, p + 512), Ok(0));
    m.record_call(297, None);
    m.note_breakpoint();
    let observed = &m.metrics.as_ref().unwrap().breakpoints;
    assert_eq!(observed.queued_self, 1);
    assert_eq!(observed.origin, original);
}

#[cfg(feature = "syscall-tail")]
#[test]
fn window_keeps_pre_handler_stderr_private_and_accepts_later_writes() {
    use crate::runtime::console::{Capture, Channel};
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let (_, mut r) = prepare(&mut m, NODEFER);
    m.metrics = Some(Box::default());
    Capture::watch_window(&mut m);
    let msg = b"internal /private/name and arbitrary content\n";
    m.capture.as_mut().unwrap().write(Channel::Error, msg).unwrap();
    m.breakpoint(&mut r);
    let origin = &m.metrics.as_ref().unwrap().breakpoints.origin;
    assert!(origin.ends_with(" stderr=Before"));
    assert!(!origin.contains("private"));
    let c = m.capture.as_mut().unwrap();
    assert_eq!(c.write(Channel::Error, &[b'x'; 4096]), Ok(4096));
    assert_eq!(c.diagnostic(), ["stderr  internal /private/name and arbitrary content"]);
    m.note_breakpoint();
    assert_eq!(m.metrics.as_ref().unwrap().breakpoints.origin.matches("stderr=").count(), 1);
}

#[cfg(feature = "syscall-tail")]
#[test]
fn empty_diagnostic_window_still_accepts_output_and_foreground_is_unchanged() {
    use crate::runtime::console::{Capture, Channel};
    let mut c = Capture::default();
    c.write(Channel::Error, b"foreground").unwrap();
    assert_eq!(c.before_breakpoint(), None);
    assert_eq!(c.write(Channel::Error, b" continued"), Ok(10));
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    m.metrics = Some(Box::default());
    Capture::watch_window(&mut m);
    m.capture.as_mut().unwrap().write(Channel::Error, b"\r\n ").unwrap();
    m.note_breakpoint();
    assert!(m.metrics.as_ref().unwrap().breakpoints.origin.ends_with(" stderr=Empty"));
    let c = m.capture.as_mut().unwrap();
    c.write(Channel::Error, b"late failure").unwrap();
    assert_eq!(c.diagnostic(), ["stderr  late failure"]);
}

#[cfg(feature = "syscall-tail")]
#[test]
fn only_original_breakpoint_returns_count_across_fork_nesting_and_failed_restores() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let (p, mut r) = prepare(&mut m, NODEFER);
    m.metrics = Some(Box::default());
    let summary = |m: &Machine| m.metrics.as_ref().unwrap().breakpoints.to_string();
    m.breakpoint(&mut r);
    let parent = r;
    let inherited = m.local.forked();
    let old = core::mem::replace(&mut m.local, inherited);
    assert_eq!(restore(&mut m, &mut r), Ok(231));
    assert_eq!(summary(&m), "frames=1 restored=0 terminated=0 invalid=0");
    m.local = old;
    r = parent;
    m.local.queue(BIT);
    m.deliver(&mut r).unwrap();
    assert_eq!(restore(&mut m, &mut r), Ok(0));
    assert_eq!(summary(&m), "frames=1 restored=0 terminated=0 invalid=0");
    m.breakpoint(&mut r);
    let saved_pc = r.rdx + GREGS + 16 * 8;
    m.vm.put(saved_pc, u64::MAX).unwrap();
    assert_eq!(restore(&mut m, &mut r), Err(14));
    assert_eq!(summary(&m), "frames=2 restored=0 terminated=0 invalid=0");
    m.vm.put(saved_pc, p + 0x200).unwrap();
    assert_eq!(m.signal_call(&mut r, [0; 6]), Ok(0));
    assert_eq!(restore(&mut m, &mut r), Ok(231));
    assert_eq!(summary(&m), "frames=2 restored=2 terminated=0 invalid=0");
    m.local.mask = BIT;
    m.breakpoint(&mut r);
    assert_eq!(summary(&m), "frames=2 restored=2 terminated=1 invalid=0");
}
