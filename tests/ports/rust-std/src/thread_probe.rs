use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

thread_local! { static VALUE: Cell<usize> = const { Cell::new(11) }; }

struct OnExit(Arc<AtomicUsize>);

impl Drop for OnExit {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Release);
    }
}

thread_local! { static ON_EXIT: RefCell<Option<OnExit>> = const { RefCell::new(None) }; }

#[cfg(target_arch = "x86_64")]
fn avx_preemption() {
    if !std::is_x86_feature_detected!("avx") {
        println!("upstream std: AVX_STATE_SKIP");
        return;
    }
    let turns = AtomicUsize::new(0);
    let exchange = |first: usize| {
        let expected: [u64; 16] =
            std::array::from_fn(|i| ((first as u64 + 1) << 32) | (i as u64 + 1));
        let mut actual = [0u64; 16];
        // SAFETY: AVX was detected above. The buffers span four unaligned YMM
        // operands. Aligned word loads/stores are atomic acquire/release on x86.
        // No calls can spill the registers while waiting for the other thread.
        unsafe {
            std::arch::asm!(
                "vmovdqu ymm0,  [{src}]",
                "vmovdqu ymm3,  [{src} + 32]",
                "vmovdqu ymm6,  [{src} + 64]",
                "vmovdqu ymm15, [{src} + 96]",
                "2:",
                "pause",
                "cmp [{turns}], {turn}",
                "jne 2b",
                "inc {turn}",
                "mov [{turns}], {turn}",
                "inc {turn}",
                "cmp {turn}, 8",
                "jb 2b",
                "vmovdqu [{dst}],      ymm0",
                "vmovdqu [{dst} + 32], ymm3",
                "vmovdqu [{dst} + 64], ymm6",
                "vmovdqu [{dst} + 96], ymm15",
                src = in(reg) expected.as_ptr(),
                dst = in(reg) actual.as_mut_ptr(),
                turns = in(reg) turns.as_ptr(),
                turn = inout(reg) first => _,
                out("ymm0") _, out("ymm3") _, out("ymm6") _, out("ymm15") _,
                options(nostack),
            );
        }
        assert_eq!(actual, expected);
    };
    thread::scope(|scope| {
        scope.spawn(|| exchange(0));
        exchange(1);
    });
    assert_eq!(turns.load(Ordering::Acquire), 8);
    println!("upstream std: AVX_STATE_PASS");
}

pub fn verify() {
    let turns = Arc::new(AtomicUsize::new(0));
    let child_turns = Arc::clone(&turns);
    let child = thread::spawn(move || {
        for n in 0..16 {
            while child_turns.load(Ordering::Acquire) != 2 * n {
                std::hint::spin_loop();
            }
            child_turns.store(2 * n + 1, Ordering::Release);
        }
    });
    // Neither participant yields or calls the kernel during the exchange.
    for n in 0..16 {
        while turns.load(Ordering::Acquire) != 2 * n + 1 {
            std::hint::spin_loop();
        }
        turns.store(2 * n + 2, Ordering::Release);
    }
    child.join().unwrap();
    #[cfg(target_arch = "x86_64")]
    avx_preemption();
    VALUE.set(42);
    let pair = Arc::new((Mutex::new(false), Condvar::new()));
    let child_pair = Arc::clone(&pair);
    let parent_id = thread::current().id();
    let child = thread::Builder::new()
        .name("worker".into())
        .stack_size(48 * 1024)
        .spawn(move || {
            assert_ne!(thread::current().id(), parent_id);
            assert_eq!(thread::current().name(), Some("worker"));
            assert_eq!(VALUE.replace(7), 11);
            let mut ready = child_pair.0.lock().unwrap();
            *ready = true;
            child_pair.1.notify_one();
            drop(ready);
            thread::yield_now();
            VALUE.get()
        })
        .unwrap();
    let guard = pair
        .1
        .wait_while(pair.0.lock().unwrap(), |ready| !*ready)
        .unwrap();
    drop(guard);
    assert_eq!(child.join().unwrap(), 7);
    assert_eq!(VALUE.get(), 42);
    // Exceed the total slot count over time. Detaching must reclaim both
    // the stack and slot, and the TLS destructor must run on every exit.
    let exits = Arc::new(AtomicUsize::new(0));
    for n in 1..=24 {
        let child_exits = Arc::clone(&exits);
        drop(thread::spawn(move || {
            ON_EXIT.with(|slot| *slot.borrow_mut() = Some(OnExit(child_exits)));
        }));
        while exits.load(Ordering::Acquire) < n {
            thread::yield_now();
        }
    }

    let mut value = 1;
    thread::scope(|scope| {
        scope.spawn(|| value += 2);
    });
    assert_eq!(value, 3);
    let start = std::time::Instant::now();
    let delay = std::time::Duration::from_millis(5);
    thread::sleep(delay);
    assert!(start.elapsed() >= delay);
    #[cfg(target_os = "orbita")]
    {
        // An 8 MiB stack spills past this fixture's initial 4 MiB ELF heap.
        let worker = thread::Builder::new()
            .stack_size(8 << 20)
            .spawn(|| 17)
            .unwrap();
        assert_eq!(worker.join().unwrap(), 17);
        // A single user arena occupies one 512 GiB page-table slot.
        let oversized = thread::Builder::new().stack_size(1 << 40).spawn(|| ());
        assert_eq!(
            oversized.unwrap_err().kind(),
            std::io::ErrorKind::OutOfMemory
        );
    }
    println!("upstream std: thread preemption, TLS, condvar and join passed");
    let cpus = thread::available_parallelism().expect("parallelism").get();
    assert!(cpus >= 1);
    println!("upstream std: available_parallelism={cpus}");
}

#[cfg(test)]
mod tests {
    #[test]
    fn thread_contract() {
        super::verify();
    }
}
