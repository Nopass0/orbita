//! Deterministic SDK contract tests. No Windows feature, drive or guest
//! binary is accessed. The same host logic drives the synthetic exits below.
use super::*;
use orbita_proto::vm::{COOKIE, STACK_TOP};
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::{Arc, Mutex},
};

const BOOT: u64 = IMAGE_BASE + 0x80;
const FAIL: i32 = 0x8007_0057_u32 as i32;

fn event(reason: u32, access: u32, port: u64, value: u64) -> Exit {
    let mut exit = Exit::default();
    exit.reason = reason;
    exit.rip = BOOT;
    exit.instruction_length_cr8 = 0x72;
    exit.access = access;
    exit.port_or_gpa = port;
    exit.rax_or_gva = value;
    exit
}

#[test]
fn direct_entry_reconstructs_both_gdt_descriptors_and_win64_home_area() {
    let registers = abi::boot_registers(BOOT).unwrap();
    let get = |id| registers.values[registers.names.iter().position(|&n| n == id).unwrap()];
    let descriptor = |value: Value| {
        let attr = value.hi >> 48;
        let limit = (value.hi as u32) >> 12;
        u64::from(limit & 0xffff)
            | (u64::from(limit & 0xf0000) << 32)
            | ((attr & 0xff) << 40)
            | ((attr & 0xf000) << 40)
    };
    assert_eq!(
        get(0x1b),
        Value {
            lo: u64::from(GDT_LIMIT) << 48,
            hi: GDT
        }
    );
    assert_eq!(get(0x1a), Value::scalar(0));
    assert_eq!(descriptor(get(0x13)), 0x00af_9b00_0000_ffff);
    assert_eq!(get(0x13).hi >> 32 & 0xffff, 8);
    for name in [0x12, 0x14, 0x15, 0x16, 0x17] {
        assert_eq!(descriptor(get(name)), 0x00cf_9300_0000_ffff);
        assert_eq!(get(name).hi >> 32 & 0xffff, 16);
    }
    assert_eq!(get(0x1c), Value::scalar(0x8001_0033));
    assert_eq!(get(0x1e), Value::scalar(PML4));
    assert_eq!(get(0x1f), Value::scalar(0x620));
    assert_eq!(get(0x2001), Value::scalar(0xd00));
    assert_eq!(get(0x10), Value::scalar(BOOT));
    assert_eq!(get(0x11), Value::scalar(2));
    assert_eq!(get(1), Value::scalar(COOKIE));
    assert_eq!(get(4), Value::scalar(STACK_TOP - 40));
    assert_eq!(get(4).lo & 15, 8);
    for entry in [
        0,
        RAM_END - 1,
        IMAGE_BASE - 1,
        IMAGE_BASE + IMAGE_LIMIT,
        u64::MAX,
    ] {
        assert!(abi::boot_registers(entry).is_err());
    }
}

#[test]
fn scalar_port_sizes_preserve_or_clear_the_correct_parts_of_rax() {
    let original = 0x1234_5678_89ab_cdef;
    for (size, output, reg) in [
        (1, 0xef, 0x1234_5678_89ab_cd10),
        (2, 0xcdef, 0x1234_5678_89ab_3210),
        (4, 0x89ab_cdef, 0x7654_3210),
    ] {
        let read = event(2, size << 1, 0xffff_0510, original)
            .decode()
            .unwrap()
            .unwrap();
        assert_eq!(read.next_rip, BOOT + 2);
        assert_eq!(read.port, 0x510);
        assert_eq!(read.size, size as usize);
        assert_eq!(read.output, None);
        assert_eq!(read.input_rax(0x7654_3210), reg);
        let write = event(2, (size << 1) | 1, 0x514, original)
            .decode()
            .unwrap()
            .unwrap();
        assert_eq!(write.output, Some(output));
    }
}

#[test]
fn faults_and_unsupported_io_report_addresses_without_retiring() {
    for flags in [0, 6, 10, 12, 14, 0x12, 0x22, 0x38] {
        assert!(event(2, flags, 0x514, 0).decode().is_err());
    }
    let mut exit = event(2, 2, 0x511, 0);
    exit.instruction_length_cr8 = 0x80;
    assert!(exit.decode().is_err());
    exit.rip = u64::MAX;
    exit.instruction_length_cr8 = 1;
    assert!(exit.decode().is_err());
    let fault = event(1, 6, 0xfee0_0000, 0)
        .decode()
        .unwrap_err()
        .to_string();
    assert!(
        fault.contains("GPA=0xfee00000") && fault.contains("execute"),
        "{fault}"
    );
    for (reason, message) in [
        (4, "exception"),
        (5, "register"),
        (6, "feature"),
        (8, "HLT"),
        (0x1000, "exit"),
    ] {
        let text = event(reason, 0, 0, 0).decode().unwrap_err().to_string();
        assert!(
            text.contains(message) && text.contains(&format!("RIP={BOOT:#x}")),
            "{text}"
        );
    }
    assert!(event(0x2001, 0, 0, 0).decode().unwrap().is_none());
}

#[test]
fn mapped_storage_is_zeroed_and_requires_full_pages() {
    for size in [0, 1, 4095, 8193, u64::MAX] {
        assert!(Ram::allocate(size).is_err());
    }
    let mut region = Ram::allocate(8192).unwrap();
    assert!(region.pointer().addr().is_multiple_of(4096));
    assert_eq!(region.bytes(), &[0; 8192]);
    region.bytes()[4096] = 42;
    assert_eq!(region.bytes()[4096], 42);
}

// A thread-local owner supports parallel tests. Only cancel() uses the
// handle from another thread, within the same scope as in production.
#[derive(Default)]
struct Driver {
    fail: &'static str,
    log: Mutex<Vec<&'static str>>,
    maps: Mutex<Vec<(u64, u64, u32)>>,
    written: Mutex<Vec<Vec<(u32, Value)>>>,
    sequence: Mutex<VecDeque<Exit>>,
    interrupted: AtomicBool,
}

thread_local! {
    static DRIVER: RefCell<Arc<Driver>> = RefCell::default();
}

impl Driver {
    fn install(fail: &'static str, steps: impl IntoIterator<Item = Exit>) -> Arc<Self> {
        let state = Arc::new(Self {
            fail,
            sequence: Mutex::new(steps.into_iter().collect()),
            ..Default::default()
        });
        DRIVER.with(|d| *d.borrow_mut() = Arc::clone(&state));
        state
    }
    fn record(&self, name: &'static str) -> i32 {
        self.log.lock().unwrap().push(name);
        if self.fail == name { FAIL } else { 0 }
    }
    fn operations(&self) -> Vec<&'static str> {
        self.log.lock().unwrap().clone()
    }
}

unsafe fn driver<'a>(handle: Handle) -> &'a Driver {
    // SAFETY: the test retains one Arc in DRIVER until teardown has joined
    // every user of this pointer. No test concurrently replaces its own Arc.
    unsafe { &*handle.cast::<Driver>() }
}

unsafe extern "system" fn capability(
    code: u32,
    output: *mut u64,
    len: u32,
    written: *mut u32,
) -> i32 {
    if code != 0 || len != 8 {
        return FAIL;
    }
    DRIVER.with(|slot| {
        let state = slot.borrow();
        // SAFETY: require_hypervisor supplies both writable values.
        unsafe {
            *output = if state.fail == "absent" { 1 << 32 } else { 1 };
            *written = if state.fail == "short" { 3 } else { 4 };
        }
        state.record("capability")
    })
}

unsafe extern "system" fn create(result: *mut Handle) -> i32 {
    DRIVER.with(|slot| {
        let state = slot.borrow();
        if state.fail != "null" {
            // SAFETY: Partition::new supplies a writable handle slot.
            unsafe {
                *result = Arc::as_ptr(&state).cast_mut().cast();
            }
        }
        state.record("create")
    })
}

unsafe extern "system" fn set(h: Handle, key: u32, ptr: *const u32, len: u32) -> i32 {
    // SAFETY: live test handle and property passed by Partition::new.
    unsafe {
        if key != 0x1fff || len != 4 || *ptr != 1 {
            return FAIL;
        }
        driver(h).record("set")
    }
}
unsafe extern "system" fn setup(h: Handle) -> i32 {
    // SAFETY: live handle from create().
    unsafe { driver(h).record("setup") }
}
unsafe extern "system" fn delete(h: Handle) -> i32 {
    // SAFETY: last use of the live handle from create().
    unsafe { driver(h).record("delete") }
}
unsafe extern "system" fn create_vp(h: Handle, index: u32, flags: u32) -> i32 {
    if index != 0 || flags != 0 {
        return FAIL;
    }
    // SAFETY: live handle from create().
    unsafe { driver(h).record("vp") }
}
unsafe extern "system" fn delete_vp(h: Handle, index: u32) -> i32 {
    if index != 0 {
        return FAIL;
    }
    // SAFETY: live handle from create().
    unsafe { driver(h).record("delete_vp") }
}

unsafe extern "system" fn map(h: Handle, addr: *mut u8, gpa: u64, len: u64, perms: u32) -> i32 {
    if addr.is_null() || addr.addr() % 4096 != 0 || len == 0 || len % 4096 != 0 {
        return FAIL;
    }
    // SAFETY: live handle from create().
    let state = unsafe { driver(h) };
    state.maps.lock().unwrap().push((gpa, len, perms));
    state.record(if gpa == 0 { "low" } else { "high" })
}
unsafe extern "system" fn unmap(h: Handle, gpa: u64, len: u64) -> i32 {
    // SAFETY: live handle from create().
    let state = unsafe { driver(h) };
    if !state
        .maps
        .lock()
        .unwrap()
        .iter()
        .any(|m| m.0 == gpa && m.1 == len)
    {
        return FAIL;
    }
    state.record(if gpa == 0 { "unmap_low" } else { "unmap_high" })
}
unsafe extern "system" fn write(
    h: Handle,
    index: u32,
    names: *const u32,
    len: u32,
    values: *const Value,
) -> i32 {
    if index != 0 || !matches!(len, 1 | 2 | 16) {
        return FAIL;
    }
    // SAFETY: caller passes equal-length valid slices for this call only.
    let (state, keys, data) = unsafe {
        (
            driver(h),
            std::slice::from_raw_parts(names, len as usize),
            std::slice::from_raw_parts(values, len as usize),
        )
    };
    state
        .written
        .lock()
        .unwrap()
        .push(keys.iter().copied().zip(data.iter().copied()).collect());
    state.record("write")
}

unsafe extern "system" fn execute(h: Handle, index: u32, raw: *mut Exit, len: u32) -> i32 {
    if index != 0 || len != 224 {
        return FAIL;
    }
    // SAFETY: live handle from create().
    let state = unsafe { driver(h) };
    let result = state.record("run");
    if result != 0 {
        return result;
    }
    if state.fail == "wait" || state.fail == "cancel" {
        let bound = std::time::Instant::now() + Duration::from_secs(3);
        while !state.interrupted.load(Ordering::Acquire) {
            if std::time::Instant::now() > bound {
                return FAIL;
            }
            thread::park_timeout(Duration::from_millis(1));
        }
    }
    let Some(next) = state.sequence.lock().unwrap().pop_front() else {
        return FAIL;
    };
    // SAFETY: run_loop owns the complete writable exit buffer.
    unsafe { *raw = next };
    0
}

unsafe extern "system" fn cancel(h: Handle, index: u32, flags: u32) -> i32 {
    if index != 0 || flags != 0 {
        return FAIL;
    }
    // SAFETY: handle lifetime extends past this thread's join.
    let state = unsafe { driver(h) };
    let result = state.record("cancel");
    state.interrupted.store(true, Ordering::Release);
    result
}

fn api() -> Api {
    Api {
        capability,
        create,
        set,
        setup,
        delete,
        create_vp,
        delete_vp,
        map,
        unmap,
        write,
        run: execute,
        cancel,
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        _module: None,
    }
}

fn prepared(api: &Api) -> Result<Partition<'_>, Error> {
    let mut owner = Partition::new(api)?;
    owner.boot(BOOT, Ram::allocate(8192)?, Ram::allocate(4096)?)?;
    Ok(owner)
}

#[test]
fn availability_does_not_map_ram_or_enter_the_guest() {
    let state = Driver::install("", []);
    Partition::new(&api()).unwrap().close().unwrap();
    assert_eq!(
        state.operations(),
        [
            "capability",
            "create",
            "set",
            "setup",
            "vp",
            "delete_vp",
            "delete"
        ]
    );
}

#[test]
fn absent_hypervisor_malformed_capability_and_partial_boot_release_only_owned_resources() {
    for (fail, tail) in [
        ("capability", &["capability"][..]),
        ("short", &["capability"][..]),
        ("absent", &["capability"][..]),
        ("create", &["create"][..]),
        ("null", &["create"][..]),
        ("set", &["set", "delete"][..]),
        ("setup", &["setup", "delete"][..]),
        ("vp", &["vp", "delete"][..]),
        ("low", &["low", "delete_vp", "delete"][..]),
        ("high", &["high", "delete_vp", "unmap_low", "delete"][..]),
        (
            "write",
            &["write", "delete_vp", "unmap_high", "unmap_low", "delete"][..],
        ),
    ] {
        let state = Driver::install(fail, []);
        assert!(prepared(&api()).is_err());
        assert!(
            state.operations().ends_with(tail),
            "{fail}: {:?}",
            state.operations()
        );
    }
}

#[test]
fn teardown_continues_on_failure_and_reports_the_hresult() {
    for fail in ["delete_vp", "unmap_high", "unmap_low", "delete"] {
        let state = Driver::install(fail, []);
        let error = prepared(&api()).unwrap().close().unwrap_err();
        assert!(error.to_string().contains("0x80070057"));
        assert!(
            state
                .operations()
                .ends_with(&["delete_vp", "unmap_high", "unmap_low", "delete"])
        );
    }
}

#[derive(Default)]
struct TestPorts {
    checks: usize,
    limit: Option<usize>,
    stopped: bool,
    values: Vec<(u16, usize, u32)>,
}
impl Bus for TestPorts {
    fn active(&mut self) -> Result<bool, Error> {
        self.checks += 1;
        if Some(self.checks) == self.limit {
            return Err("test timeout".into());
        }
        Ok(!self.stopped)
    }
    fn read_port(&mut self, port: u16, width: usize) -> u32 {
        self.values.push((port, width, 0));
        0x5678_9abc
    }
    fn write_port(
        &mut self,
        port: u16,
        width: usize,
        value: u32,
        low: &mut [u8],
    ) -> Result<(), Error> {
        self.values.push((port, width, value));
        match port {
            0x514 => low[32] = value as u8,
            0x528 => self.stopped = true,
            _ => return Err("test port error".into()),
        }
        Ok(())
    }
}

#[test]
fn io_resume_updates_only_requested_registers_and_shutdown_never_reenters() {
    let state = Driver::install(
        "",
        [
            event(0x2001, 0, 0, 0),
            event(2, 4, 0x510, 0x1234_5678_abcd_ef01),
            event(2, 3, 0x514, 0xf1a2),
            event(2, 9, 0x528, 0),
        ],
    );
    let api = api();
    let mut vm = prepared(&api).unwrap();
    assert_eq!(
        state.maps.lock().unwrap().as_slice(),
        [(0, 8192, 3), (IMAGE_BASE, 4096, 7)]
    );
    let mut ports = TestPorts::default();
    vm.run(&mut ports, KICK).unwrap();
    assert_eq!(
        ports.values,
        [(0x510, 2, 0), (0x514, 1, 0xa2), (0x528, 4, 0)]
    );
    assert_eq!(vm.ram[0].as_mut().unwrap().memory.bytes()[32], 0xa2);
    let updates = state.written.lock().unwrap();
    assert_eq!(updates.len(), 3);
    assert_eq!(
        updates[1],
        [
            (0x10, Value::scalar(BOOT + 2)),
            (0, Value::scalar(0x1234_5678_abcd_9abc))
        ]
    );
    assert_eq!(updates[2], [(0x10, Value::scalar(BOOT + 2))]);
    vm.close().unwrap();
    assert_eq!(
        state.operations().iter().filter(|op| **op == "run").count(),
        4
    );
}

#[test]
fn run_errors_port_errors_and_halts_abort_before_any_resume() {
    for (fail, exit, expected) in [
        ("run", event(2, 8, 0x510, 0), "WHvRunVirtualProcessor"),
        ("", event(2, 9, 0x900, 0), "test port error"),
        ("", event(8, 0, 0, 0), "HLT"),
        ("", event(1, 5, 0xfec0_0000, 0), "0xfec00000"),
    ] {
        let state = Driver::install(fail, [exit]);
        let error = prepared(&api())
            .unwrap()
            .run(&mut TestPorts::default(), KICK)
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error:?}");
        assert_eq!(state.written.lock().unwrap().len(), 1);
        assert!(
            state
                .operations()
                .ends_with(&["delete_vp", "unmap_high", "unmap_low", "delete"])
        );
    }
}

#[test]
fn watchdog_can_cancel_a_cpu_with_no_ports_and_joins_before_unmap() {
    for fail in ["wait", "cancel"] {
        let state = Driver::install(fail, [event(0x2001, 0, 0, 0)]);
        let mut bus = TestPorts {
            limit: Some(2),
            ..Default::default()
        };
        let result = prepared(&api())
            .unwrap()
            .run(&mut bus, Duration::from_millis(2))
            .unwrap_err();
        let expected = if fail == "wait" {
            "test timeout"
        } else {
            "WHvCancelRunVirtualProcessor"
        };
        assert!(result.to_string().contains(expected), "{result:?}");
        let log = state.operations();
        assert!(
            log.contains(&"cancel")
                && log.ends_with(&["delete_vp", "unmap_high", "unmap_low", "delete"]),
            "{log:?}"
        );
        assert_eq!(state.written.lock().unwrap().len(), 1);
        assert!(bus.values.is_empty());
    }
}

#[test]
fn already_expired_deadline_prevents_first_entry() {
    let state = Driver::install("", []);
    let mut bus = TestPorts {
        limit: Some(1),
        ..Default::default()
    };
    assert!(prepared(&api()).unwrap().run(&mut bus, KICK).is_err());
    assert!(!state.operations().contains(&"run"));
}
