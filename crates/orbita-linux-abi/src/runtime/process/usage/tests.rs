use super::*;
use crate::{context::Registers, image::tests::sample, memory::PAGE, store::Store};
use core::time::Duration;

fn charge(m: &mut Machine<'_>, user_ns: u64, system_ns: u64) {
    m.family
        .charge_cpu(&mut m.local, CpuTime { user_ns, system_ns });
}

fn usage(m: &mut Machine<'_>, who: u64, p: u64) -> Result<u64> {
    m.syscall(
        &mut Registers {
            rax: 98,
            ..Default::default()
        },
        [who, p, 0, 0, 0, 0],
    )
}

fn fields(m: &Machine<'_>, p: u64) -> [u64; 18] {
    core::array::from_fn(|i| m.vm.word(p + i as u64 * 8).unwrap())
}

#[test]
fn exact_timevals_and_cpu_clocks_ignore_elapsed_wall_time() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(PAGE * 2, PAGE, 3).unwrap() + PAGE - 63;
    // A whole second of scheduler delay changes neither CPU clock.
    m.start = m.start.checked_sub(Duration::from_secs(1)).unwrap();
    charge(&mut m, 999_999_999, 2_000_233_400);
    charge(&mut m, 1_001, 600);
    assert_eq!(usage(&mut m, 0, p), Ok(0));
    assert_eq!(
        fields(&m, p),
        [1, 1, 2, 234, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(usage(&mut m, 1, p), Ok(0));
    assert_eq!(&fields(&m, p)[..5], &[1, 1, 2, 234, 8]);
    for id in [2, 3] {
        m.clock(id, p, false).unwrap();
        assert_eq!(m.vm.word(p), Ok(3));
        assert_eq!(m.vm.word(p + 8), Ok(235_000));
    }
    for children in [u64::MAX, u64::from(u32::MAX)] {
        assert_eq!(usage(&mut m, children, p), Ok(0));
        assert_eq!(fields(&m, p), [0; 18]);
    }
}

#[test]
fn bad_selector_and_unwritable_tail_never_modify_a_prefix() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let base = m.vm.allocate(PAGE * 2, PAGE, 3).unwrap();
    let p = base + PAGE - 143;
    m.vm.write(p, &[0xaa; 144]).unwrap();
    m.vm.protect(base + PAGE, PAGE, 1).unwrap();
    assert_eq!(usage(&mut m, 2, 0), Err(22));
    assert_eq!(usage(&mut m, u64::MAX - 1, p), Err(22));
    assert_eq!(usage(&mut m, 0, 0), Err(14));
    assert_eq!(usage(&mut m, 1, p), Err(14));
    assert_eq!(m.vm.read(p, 144).unwrap(), [0xaa; 144]);
}

#[test]
fn synchronous_device_wait_is_not_system_cpu_even_on_a_failed_read() {
    let start = || SystemStart {
        at: Instant::now(),
        io: Some((5_000, 11)),
    };
    let charged = start().completed(1_004_321, Some((1_005_000, 16)), true);
    assert_eq!(charged.cpu.system_ns, 4321);
    assert_eq!((charged.blocks, charged.major, charged.minor), (5, 1, 0));
    let hit = start().completed(1_234, Some((5_000, 11)), true);
    assert_eq!((hit.cpu.system_ns, hit.major, hit.minor), (1_234, 0, 1));
    let failed = start().completed(4_500, Some((9_500, 11)), false);
    assert_eq!(
        (failed.cpu.system_ns, failed.blocks, failed.major),
        (0, 0, 0)
    );
    assert_eq!(start().completed(3_000_000, None, false).cpu.system_ns, 0);
}

#[test]
fn sibling_starts_clean_and_its_work_survives_thread_exit() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(PAGE * 2, PAGE, 3).unwrap();
    let mut r = Registers::default();
    charge(&mut m, 20_000, 3_000);
    let tid = m.thread(&r, [0x10100, p + PAGE * 2, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, tid);
    assert_eq!(m.cpu_duration(true), Duration::ZERO);
    assert_eq!(m.cpu_duration(false), Duration::from_micros(23));
    charge(&mut m, 10_000, 30_000);
    assert_eq!(usage(&mut m, 1, p), Ok(0));
    assert_eq!(&fields(&m, p)[..5], &[0, 10, 0, 30, 8]);
    m.exit_thread(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, 1);
    assert_eq!(m.cpu_duration(true), Duration::from_micros(23));
    assert_eq!(m.cpu_duration(false), Duration::from_micros(63));
    assert_eq!(usage(&mut m, 1, p), Ok(0));
    assert_eq!(&fields(&m, p)[16..], &[0, 1]);
}

#[test]
fn waitid_peek_and_failed_wait4_leave_one_reapable_usage_record() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    charge(&mut m, 20_000, 3_000);
    let child = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(m.cpu_duration(false), Duration::ZERO);
    assert_eq!(m.cpu_duration(true), Duration::ZERO);
    charge(&mut m, 1_100_000, 2_400_000);
    let extra = m.vm.allocate(PAGE * 3, PAGE, 3).unwrap();
    m.vm.release(extra, 3 * PAGE).unwrap();
    m.exit = Some(7);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    let record = [0, 1100, 0, 2400, 16];
    for _ in 0..2 {
        assert_eq!(m.waitid([1, child, p + 256, 4 | 0x1000000, p, 0]), Ok(0));
        assert_eq!(&fields(&m, p)[..5], &record);
    }
    assert_eq!(m.wait4([child, p + 256, 0, p + PAGE - 8, 0, 0]), Err(14));
    assert_eq!(usage(&mut m, u64::MAX, p), Ok(0));
    assert_eq!(fields(&m, p), [0; 18]);
    assert_eq!(m.wait4([child, 0, 0, p, 0, 0]), Ok(child));
    assert_eq!(&fields(&m, p)[..5], &record);
    assert_eq!(m.wait4([child, 0, 0, p, 0, 0]), Err(10));
    assert_eq!(usage(&mut m, u64::MAX, p), Ok(0));
    assert_eq!(&fields(&m, p)[..5], &record);
    assert_eq!(usage(&mut m, 0, p), Ok(0));
    assert_eq!(&fields(&m, p)[..5], &[0, 20, 0, 3, 4]);
}

#[test]
fn reaped_descendants_add_cpu_before_rounding_and_keep_the_largest_peak() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    let child = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), child);
    charge(&mut m, 999, 15_400);
    let grand = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), grand);
    charge(&mut m, 1, 600);
    m.vm.allocate(PAGE * 5, PAGE, 3).unwrap();
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(m.wait4([grand, 0, 0, 0, 0, 0]), Ok(grand));
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.wait4([child, 0, 0, p, 0, 0]), Ok(child));
    assert_eq!(&fields(&m, p)[..5], &[0, 1, 0, 16, 24]);
    assert_eq!(usage(&mut m, u64::MAX, p), Ok(0));
    assert_eq!(&fields(&m, p)[..5], &[0, 1, 0, 16, 24]);
}

#[test]
fn exec_preserves_cpu_and_previous_peak_without_charge_on_failed_replacement() {
    let mut fs = Store::new();
    fs.insert("/bin/tool", sample());
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    let extra = m.vm.allocate(10 << 20, PAGE, 3).unwrap();
    let peak = m.vm.peak_resident_kib();
    m.vm.release(extra, 10 << 20).unwrap();
    charge(&mut m, 123_000, 456_000);
    m.vm.write(p, b"/not-an-image\0").unwrap();
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(2));
    assert_eq!(m.cpu_duration(false), Duration::from_micros(579));
    m.vm.write(p, b"/bin/tool\0").unwrap();
    m.execve(&mut r, p, 0, 0).unwrap();
    assert!(m.vm.peak_resident_kib() < peak);
    for who in [0, 1] {
        let report = m.usage_for(who).unwrap();
        assert_eq!(report.peak_kib, peak);
        assert_eq!(
            (report.cpu.user_ns, report.cpu.system_ns),
            (123_000, 456_000)
        );
    }
}
