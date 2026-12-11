//! Guest verification of the single-threaded std synchronization fallbacks.
use std::sync::{Arc, Condvar, Mutex, Once, RwLock};

/// Verify Mutex, Once, RwLock and the non-blocking Condvar operations.
pub(crate) fn verify() {
    let mutex = Mutex::new(5);
    *mutex.lock().unwrap() += 1;
    assert_eq!(*mutex.lock().unwrap(), 6);
    assert!(mutex.try_lock().is_ok());

    let once = Once::new();
    let mut calls = 0;
    once.call_once(|| calls += 1);
    once.call_once(|| calls += 1);
    assert_eq!(calls, 1);
    assert!(once.is_completed());

    let lock = RwLock::new(7);
    assert_eq!(*lock.read().unwrap(), 7);
    *lock.write().unwrap() = 8;
    assert_eq!(*lock.read().unwrap(), 8);

    let pair = Arc::new((Mutex::new(false), Condvar::new()));
    let (state, condvar) = &*pair;
    let mut guard = state.lock().unwrap();
    *guard = true;
    condvar.notify_one();
    condvar.notify_all();
    drop(guard);
    assert!(*state.lock().unwrap());
    println!("upstream std: Mutex, Once, RwLock and Condvar passed");
}
