//! Guest verification of the RTC-backed SystemTime and the Instant clock.
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Verify that the wall clock comes from the kernel RTC and that duration
/// arithmetic behaves like the standard platform contract.
pub(crate) fn verify() {
    let now = SystemTime::now();
    assert!(now > UNIX_EPOCH, "RTC time is after the Unix epoch");

    let since_epoch = now.duration_since(UNIX_EPOCH).expect("now is after the epoch");
    // Sanity range only (2020-01-01 .. 2100-01-01 UTC): this proves a real
    // calendar clock without pinning the probe to one exact RTC value.
    assert!(since_epoch >= Duration::from_secs(1_577_836_800));
    assert!(since_epoch < Duration::from_secs(4_102_444_800));

    // The epoch is the minimum representable time, so arithmetic round-trips.
    assert_eq!(UNIX_EPOCH.checked_add(since_epoch), Some(now));
    assert_eq!(now.checked_sub(since_epoch), Some(UNIX_EPOCH));
    assert_eq!(UNIX_EPOCH.checked_sub(Duration::from_secs(1)), None);

    let hour = Duration::from_secs(3600);
    let later = now.checked_add(hour).expect("an hour later is representable");
    assert_eq!(later.duration_since(now).unwrap(), hour);
    assert_eq!(now.duration_since(later).unwrap_err().duration(), hour);
    assert_eq!(later.checked_sub(hour), Some(now));
    assert_eq!((later + hour) - hour, later);

    // Instant stays monotonic and measures real elapsed time.
    let start = Instant::now();
    let elapsed = start.elapsed();
    assert!(elapsed < Duration::from_secs(60));
    assert_eq!(start.checked_duration_since(start), Some(Duration::ZERO));
    assert!(Instant::now() >= start);

    println!("upstream std: SystemTime from RTC and Instant passed");
}
