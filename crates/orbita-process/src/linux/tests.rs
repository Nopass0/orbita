use super::*;

struct Ram([u8; 4096]);
impl Memory for Ram {
    fn read(&self, at: u64, len: usize) -> Option<&[u8]> {
        self.0.get(at as usize..)?.get(..len)
    }
    fn writable(&self, at: u64, len: usize) -> bool {
        at != 0 && self.read(at, len).is_some()
    }
    fn write(&mut self, at: u64, data: &[u8]) -> bool {
        if !self.writable(at, data.len()) {
            return false;
        }
        self.0[at as usize..at as usize + data.len()].copy_from_slice(data);
        true
    }
    fn now(&self) -> u64 {
        300
    }
}

fn init() -> (Linux<u32>, Ram, Frame<u32>) {
    let frame = Frame {
        registers: 51,
        sp: 3000,
        fs: 840,
        value: 0,
        retry: false,
    };
    (Linux::new(9, b"/bin/tool", b"/home"), Ram([0; 4096]), frame)
}
fn call(
    l: &mut Linux<u32>,
    mem: &mut Ram,
    frame: Frame<u32>,
    nr: u64,
    args: [u64; 6],
) -> Frame<u32> {
    let Some(Next::Resume(frame)) = l.syscall(mem, frame, nr, args) else {
        panic!("nr={nr}")
    };
    frame
}
fn clone(l: &mut Linux<u32>, mem: &mut Ram, frame: Frame<u32>) -> Frame<u32> {
    call(l, mem, frame, 56, [0x7d0f00, 4000, 300, 304, 1200, 0])
}

#[test]
fn clone_shares_memory_but_not_stack_or_tls_and_wakes_the_joiner() {
    let (mut l, mut mem, mut f) = init();
    assert_eq!(l.tid(), 9);
    f = clone(&mut l, &mut mem, f);
    assert_eq!(l.thread_count(), 2);
    assert_eq!(f.value, 10);
    assert_eq!(number(&mem.0[300..]), 10);
    assert_eq!(f.fs, 840);
    assert!(mem.write(304, &10u32.to_le_bytes()));
    f = call(&mut l, &mut mem, f, 202, [304, 128, 10, 0, 0, 0]);
    assert_eq!((l.tid(), f.sp, f.fs, f.value), (10, 4000, 1200, 0));
    f = call(&mut l, &mut mem, f, 60, [0; 6]);
    assert_eq!((l.tid(), f.sp, f.fs, f.value), (9, 3000, 840, 0));
    assert_eq!(number(&mem.0[304..]), 0);
    assert_eq!(l.thread_count(), 1);
    assert_eq!(l.syscall(&mut mem, f, 231, [25; 6]), Some(Next::Exit(25)));
}

#[test]
fn bad_clone_and_futex_arguments_never_create_a_waiter() {
    let (mut l, mut mem, f) = init();
    assert_eq!(
        call(&mut l, &mut mem, f, 56, [0x7d0f00, 0, 300, 304, 1200, 0]).value,
        FAULT
    );
    assert_eq!(
        call(
            &mut l,
            &mut mem,
            f,
            56,
            [0x7d0f00, 3200, 4094, 304, 1200, 0]
        )
        .value,
        FAULT
    );
    for (a, err) in [
        ([17, 0, 0, 0, 0, 0], INVALID),
        ([16, 0, 1, 0, 0, 0], AGAIN),
        ([16, 9, 0, 0, 0, 0], INVALID),
        ([16, 0, 0, 80, 0, 0], TIMEOUT),
        ([16, 0, 0, 0, 0, 0], INTERRUPT),
    ] {
        assert_eq!(call(&mut l, &mut mem, f, 202, a).value, err);
    }
    assert_eq!(l.thread_count(), 1);
    assert_eq!(
        call(&mut l, &mut mem, f, 158, [0x1002, u64::MAX, 0, 0, 0, 0]).fs,
        840
    );
}

#[test]
fn timer_keeps_registers_and_futex_wake_mask_selects_waiters() {
    let (mut l, mut mem, f) = init();
    let mut parent = clone(&mut l, &mut mem, f);
    parent.value = 700;
    let Next::Resume(child) = l.tick(parent, 100) else {
        panic!()
    };
    assert_eq!(l.tid(), 10);
    assert_eq!(
        call(&mut l, &mut mem, child, 202, [32, 9, 0, 0, 0, 4]),
        parent
    );
    assert_eq!(
        call(&mut l, &mut mem, parent, 202, [32, 10, 1, 0, 0, 2]).value,
        0
    );
    assert_eq!(
        call(&mut l, &mut mem, parent, 202, [32, 10, 1, 0, 0, 4]).value,
        1
    );
    assert_eq!(l.tick(parent, 200), Next::Resume(child));
}

#[test]
fn eventfd_and_epoll_wake_across_duplicated_descriptors() {
    let (mut l, mut mem, f) = init();
    let q = call(&mut l, &mut mem, f, 291, [0; 6]).value;
    let event = call(&mut l, &mut mem, f, 290, [0, 0x80800, 0, 0, 0, 0]).value;
    let other = call(&mut l, &mut mem, f, 72, [q, 1030, 3, 0, 0, 0]).value;
    assert_eq!((q, event, other), (3, 4, 5));
    mem.write(64, &0x80000001u32.to_le_bytes());
    mem.write(68, &79u64.to_le_bytes());
    assert_eq!(
        call(&mut l, &mut mem, f, 233, [q, 1, event, 64, 0, 0]).value,
        0
    );
    assert_eq!(call(&mut l, &mut mem, f, 3, [q, 0, 0, 0, 0, 0]).value, 0);
    let parent = clone(&mut l, &mut mem, f);
    let poll = [other, 88, 10, u64::MAX, 0, 0];
    let child = call(&mut l, &mut mem, parent, 281, poll);
    assert_eq!(l.tid(), 10);
    mem.write(104, &13u64.to_le_bytes());
    assert_eq!(
        call(&mut l, &mut mem, child, 1, [event, 104, 8, 0, 0, 0]).value,
        8
    );
    let Next::Resume(retry) = l.tick(child, 100) else {
        panic!()
    };
    assert!(retry.retry);
    assert_eq!(retry.value, 281);
    assert_eq!(call(&mut l, &mut mem, retry, 281, poll).value, 1);
    assert_eq!(number(&mem.0[88..]), 1);
    assert_eq!(word(&mem.0[92..]), 79);
    assert_eq!(
        call(&mut l, &mut mem, parent, 232, [other, 88, 10, 0, 0, 0]).value,
        0
    );
    assert_eq!(
        call(&mut l, &mut mem, parent, 0, [event, 120, 8, 0, 0, 0]).value,
        8
    );
    assert_eq!(word(&mem.0[120..]), 13);
    assert_eq!(
        call(&mut l, &mut mem, parent, 0, [event, 120, 8, 0, 0, 0]).value,
        AGAIN
    );
}

#[test]
fn local_stream_pair_preserves_data_on_fault_and_returns_eof_after_last_close() {
    let (mut l, mut mem, f) = init();
    assert_eq!(
        call(&mut l, &mut mem, f, 53, [1, 0x80801, 0, 28, 0, 0]).value,
        0
    );
    assert_eq!((number(&mem.0[28..]), number(&mem.0[32..])), (3, 4));
    mem.write(64, b"content");
    assert_eq!(call(&mut l, &mut mem, f, 1, [3, 64, 7, 0, 0, 0]).value, 7);
    assert_eq!(
        call(&mut l, &mut mem, f, 0, [4, 4092, 7, 0, 0, 0]).value,
        FAULT
    );
    assert_eq!(call(&mut l, &mut mem, f, 0, [4, 128, 7, 0, 0, 0]).value, 7);
    assert_eq!(&mem.0[128..135], b"content");
    assert_eq!(call(&mut l, &mut mem, f, 3, [3, 0, 0, 0, 0, 0]).value, 0);
    assert_eq!(call(&mut l, &mut mem, f, 0, [4, 128, 7, 0, 0, 0]).value, 0);
}

#[test]
fn signal_stack_process_paths_and_masks_use_checked_per_thread_storage() {
    let (mut l, mut mem, f) = init();
    mem.write(120, b"/proc/self/exe\0");
    assert_eq!(
        call(&mut l, &mut mem, f, 89, [120, 144, 6, 0, 0, 0]).value,
        6
    );
    assert_eq!(&mem.0[144..150], b"/bin/t");
    assert_eq!(call(&mut l, &mut mem, f, 79, [144, 6, 0, 0, 0, 0]).value, 6);
    assert_eq!(&mem.0[144..150], b"/home\0");
    mem.write(64, &u64::MAX.to_le_bytes());
    assert_eq!(call(&mut l, &mut mem, f, 14, [2, 64, 72, 8, 0, 0]).value, 0);
    assert_eq!(call(&mut l, &mut mem, f, 14, [2, 0, 72, 8, 0, 0]).value, 0);
    assert_eq!(word(&mem.0[72..]), u64::MAX & !((1 << 8) | (1 << 18)));
    assert_eq!(call(&mut l, &mut mem, f, 131, [0, 80, 0, 0, 0, 0]).value, 0);
    assert_eq!(number(&mem.0[88..]), 2);
    assert_eq!(
        call(&mut l, &mut mem, f, 13, [9, 88, 0, 8, 0, 0]).value,
        INVALID
    );
    assert_eq!(
        call(&mut l, &mut mem, f, 13, [11, 4090, 0, 8, 0, 0]).value,
        FAULT
    );
}

fn mounted() -> (Linux<u32>, Ram, Frame<u32>) {
    let (mut l, mut mem, f) = init();
    l.mount(
        alloc::sync::Arc::new(b"original".to_vec()),
        "/home/user",
        4033,
        4321,
    )
    .unwrap();
    assert!(
        l.mount(alloc::sync::Arc::new(Vec::new()), "/", 0, 0)
            .is_err()
    );
    mem.write(20, b"/proc/self/exe\0");
    mem.write(60, b"/home/user/test\0");
    mem.write(90, b"/home/user/test/file\0");
    mem.write(125, b"/home/user/test/alias\0");
    mem.write(160, b"/bin/tool\0");
    (l, mem, f)
}

#[test]
fn executable_stat_readlink_and_read_only_contents_share_the_admitted_image() {
    let (mut l, mut mem, f) = mounted();
    macro_rules! run {
        ($nr:expr, $args:expr) => {
            call(&mut l, &mut mem, f, $nr, $args).value
        };
    }
    assert_eq!(run!(89, [20, 200, 40, 0, 0, 0]), 9);
    assert_eq!(mem.read(200, 9), Some(&b"/bin/tool"[..]));
    assert_eq!(run!(89, [160, 200, 40, 0, 0, 0]), INVALID);
    assert_eq!(run!(6, [20, 200, 0, 0, 0, 0]), 0);
    assert_eq!(number(&mem.0[224..]) & 0o170000, 0o120000);
    assert_eq!(run!(4, [20, 200, 0, 0, 0, 0]), 0);
    assert_eq!(number(&mem.0[224..]), 0o100555);
    assert_eq!(number(&mem.0[228..]), 4033);
    assert_eq!(number(&mem.0[232..]), 4321);
    assert_eq!(word(&mem.0[248..]), 8);
    assert_eq!(run!(2, [20, 0x20000, 0, 0, 0, 0]), -40i64 as u64);
    assert_eq!(run!(2, [20, 1, 0, 0, 0, 0]), -26i64 as u64);
    assert_eq!(run!(76, [20, 0, 0, 0, 0, 0]), -26i64 as u64);
    let fd = run!(2, [20, 0, 0, 0, 0, 0]);
    assert_eq!(fd, 3);
    assert_eq!(run!(0, [fd, 4094, 8, 0, 0, 0]), FAULT);
    assert_eq!(run!(0, [fd, 200, 64, 0, 0, 0]), 8);
    assert_eq!(mem.read(200, 8), Some(&b"original"[..]));
    assert_eq!(run!(0, [fd, 200, 64, 0, 0, 0]), 0);
    assert_eq!(run!(1, [fd, 200, 8, 0, 0, 0]), BAD_FD);
    assert_eq!(run!(4, [20, 4095, 0, 0, 0, 0]), FAULT);
    assert_eq!(run!(4, [u64::MAX, 200, 0, 0, 0, 0]), FAULT);
}

#[test]
fn private_directory_handles_and_flock_release_on_last_close() {
    let (mut l, mut mem, f) = mounted();
    macro_rules! run {
        ($nr:expr, $args:expr) => {
            call(&mut l, &mut mem, f, $nr, $args).value
        };
    }
    assert_eq!(run!(83, [90, 0o777, 0, 0, 0, 0]), NO_ENTRY);
    assert_eq!(run!(83, [60, 0o777, 0, 0, 0, 0]), 0);
    assert_eq!(run!(83, [60, 0o777, 0, 0, 0, 0]), -17i64 as u64);
    assert_eq!(run!(4, [60, 200, 0, 0, 0, 0]), 0);
    assert_eq!(number(&mem.0[224..]), 0o040755);
    assert_eq!(run!(90, [60, 0o700, 0, 0, 0, 0]), 0);
    let dir = run!(2, [60, 0x98000, 0, 0, 0, 0]);
    assert_eq!(dir, 3);
    assert_eq!(run!(217, [dir, 400, 1, 0, 0, 0]), INVALID);
    assert_eq!(run!(217, [dir, 4090, 256, 0, 0, 0]), FAULT);
    assert_eq!(run!(217, [dir, 400, 256, 0, 0, 0]), 48);
    assert_eq!(run!(217, [dir, 400, 256, 0, 0, 0]), 0);
    mem.write(300, b"file\0");
    let fd = run!(257, [dir, 300, 0x80042, 0o666, 0, 0]);
    assert_eq!(fd, 4);
    let other = run!(2, [90, 2, 0, 0, 0, 0]);
    assert_eq!(other, 5);
    assert_eq!(run!(73, [fd, 6, 0, 0, 0, 0]), 0);
    let dup = run!(32, [fd, 0, 0, 0, 0, 0]);
    assert_eq!(run!(3, [fd, 0, 0, 0, 0, 0]), 0);
    assert_eq!(run!(73, [other, 6, 0, 0, 0, 0]), AGAIN);
    assert_eq!(run!(3, [dup, 0, 0, 0, 0, 0]), 0);
    assert_eq!(run!(73, [other, 6, 0, 0, 0, 0]), 0);
    assert_eq!(run!(88, [160, 125, 0, 0, 0, 0]), 0);
    assert_eq!(run!(89, [125, 400, 5, 0, 0, 0]), 5);
    assert_eq!(mem.read(400, 5), Some(&b"/bin/"[..]));
    assert_eq!(run!(8, [dir, 0, 0, 0, 0, 0]), 0);
    let len = run!(217, [dir, 400, 256, 0, 0, 0]);
    assert!(len > 48 && len <= 256);
    let names = mem.read(400, len as usize).unwrap();
    assert!(names.windows(6).any(|s| s == b"alias\0"));
    assert!(names.windows(5).any(|s| s == b"file\0"));
    assert_eq!(run!(87, [125, 0, 0, 0, 0, 0]), 0);
    assert_eq!(run!(89, [125, 400, 5, 0, 0, 0]), NO_ENTRY);
    let (mut sibling, mut data, frame) = mounted();
    assert_eq!(
        call(&mut sibling, &mut data, frame, 4, [90, 200, 0, 0, 0, 0]).value,
        NO_ENTRY
    );
}

#[test]
fn positional_io_checks_offsets_and_keeps_cursors_shared_only_on_dup() {
    let (mut l, mut mem, f) = mounted();
    macro_rules! run {
        ($nr:expr, $args:expr) => {
            call(&mut l, &mut mem, f, $nr, $args).value
        };
    }
    assert_eq!(run!(83, [60, 0o700, 0, 0, 0, 0]), 0);
    let fd = run!(2, [90, 0x42, 0o600, 0, 0, 0]);
    assert_eq!(fd, 3);
    let dup = run!(32, [fd, 0, 0, 0, 0, 0]);
    assert_eq!(dup, 4);
    mem.write(400, b"abc");
    assert_eq!(run!(1, [fd, 400, 3, 0, 0, 0]), 3);
    assert_eq!(run!(18, [fd, 400, 3, 5, 0, 0]), 3);
    assert_eq!(run!(8, [dup, 0, 1, 0, 0, 0]), 3);
    assert_eq!(run!(0, [dup, 410, 10, 0, 0, 0]), 5);
    assert_eq!(mem.read(410, 5), Some(&b"\0\0abc"[..]));
    assert_eq!(run!(0, [fd, 410, 10, 0, 0, 0]), 0);
    assert_eq!(run!(17, [fd, 500, 8, 0, 0, 0]), 8);
    assert_eq!(mem.read(500, 8), Some(&b"abc\0\0abc"[..]));
    assert_eq!(run!(77, [fd, 1 << 35, 0, 0, 0, 0]), -28i64 as u64);
    assert_eq!(run!(8, [fd, 0, 2, 0, 0, 0]), 8);
    assert_eq!(run!(8, [dup, -9i64 as u64, 1, 0, 0, 0]), INVALID);
    assert_eq!(run!(8, [fd, 0, 1, 0, 0, 0]), 8);
}
