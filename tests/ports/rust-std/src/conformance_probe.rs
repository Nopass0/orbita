//! Broad standard-library conformance subset.
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::{mpsc, Arc, Barrier, Condvar, LazyLock, Mutex, OnceLock, RwLock, Weak};
use std::time::Duration;

static LAZY: LazyLock<usize> = LazyLock::new(|| 7);

pub(crate) fn verify() {
    // Channels across threads: both blocking and bounded.
    let (sender, receiver) = mpsc::channel::<usize>();
    let handle = std::thread::spawn(move || {
        for value in 0..8 {
            sender.send(value).unwrap();
        }
    });
    let received: Vec<usize> = receiver.iter().collect();
    handle.join().unwrap();
    assert_eq!(received, (0..8).collect::<Vec<_>>());

    let (sender, receiver) = mpsc::sync_channel::<&str>(2);
    sender.send("a").unwrap();
    sender.try_send("b").unwrap();
    assert!(sender.try_send("c").is_err());
    assert_eq!(receiver.recv().unwrap(), "a");
    assert_eq!(receiver.try_recv().unwrap(), "b");
    assert!(receiver.try_recv().is_err());
    drop(sender);

    static ONCE: OnceLock<u64> = OnceLock::new();
    assert_eq!(ONCE.get(), None);
    assert_eq!(*ONCE.get_or_init(|| 42), 42);
    assert_eq!(*ONCE.get_or_init(|| 0), 42);
    assert_eq!(*LAZY, 7);

    let barrier = Arc::new(Barrier::new(2));
    let other = Arc::clone(&barrier);
    let handle = std::thread::spawn(move || other.wait());
    barrier.wait();
    handle.join().unwrap();

    let strong = Arc::new(5);
    let weak: Weak<i32> = Arc::downgrade(&strong);
    assert_eq!(*weak.upgrade().unwrap(), 5);
    drop(strong);
    assert!(weak.upgrade().is_none());

    let mut map: BTreeMap<&str, u32> = BTreeMap::new();
    map.insert("b", 2);
    map.insert("a", 1);
    assert_eq!(map.keys().copied().collect::<Vec<_>>(), ["a", "b"]);
    let mut hash: HashMap<u32, u32> = HashMap::new();
    hash.insert(1, 2);
    assert_eq!(hash.get(&1), Some(&2));
    let mut queue: VecDeque<u8> = VecDeque::new();
    queue.push_back(1);
    queue.push_front(0);
    assert_eq!(queue.pop_front(), Some(0));
    let mut text = String::new();
    write!(&mut text, "{:>5}|{:.2}|{:x}", 7, 1.5, 255).unwrap();
    assert_eq!(text, "    7|1.50|ff");

    let path = std::path::Path::new("/home/user/file.txt");
    assert_eq!(path.file_name().unwrap(), "file.txt");
    assert_eq!(path.parent().unwrap(), std::path::Path::new("/home/user"));
    assert_eq!(path.extension().unwrap(), "txt");
    let name = std::ffi::OsString::from("orbita");
    assert_eq!(name.as_encoded_bytes(), b"orbita");
    assert_eq!(std::ffi::OsStr::new("orbita"), name.as_os_str());
    assert_eq!(f64::from_bits(1.5f64.to_bits()), 1.5);
    assert_eq!(i32::from_str_radix("-101", 2), Ok(-5));
    assert_eq!(u64::MAX.checked_mul(2), None);
    assert_eq!(std::num::NonZero::new(3u32).unwrap().get(), 3);

    // Panics abort on Orbita, so test contention instead of poisoning.
    let mutex = Mutex::new(1);
    let guard = mutex.lock().unwrap();
    assert!(mutex.try_lock().is_err());
    drop(guard);
    assert!(mutex.try_lock().is_ok());

    let rw = RwLock::new(9);
    assert_eq!(*rw.read().unwrap(), 9);
    *rw.write().unwrap() = 10;
    assert_eq!(*rw.read().unwrap(), 10);
    let pair = (Mutex::new(false), Condvar::new());
    let guard = pair.0.lock().unwrap();
    let _ = pair.1.wait_timeout(guard, Duration::from_millis(1)).unwrap();
    println!("upstream std: collections, channels, sync and formatting conformance passed");
}
