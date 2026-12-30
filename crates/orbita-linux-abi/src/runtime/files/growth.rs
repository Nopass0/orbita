//! Keep the usual geometric growth for a private byte vector while it fits.
//! A failed realloc leaves the old allocation live. A smaller request can
//! then fit the free region directly following that allocation.
use alloc::vec::Vec;

const MAX: usize = 512 << 20;
const EXTRA: usize = 8 << 20;

pub(super) fn reserve(bytes: &mut Vec<u8>, extent: usize) -> Result<(), ()> {
    let len = bytes.len();
    reserve_with(bytes.capacity(), extent, |target| {
        bytes.try_reserve_exact(target - len).is_ok()
    })
}

fn reserve_with(
    capacity: usize,
    extent: usize,
    mut attempt: impl FnMut(usize) -> bool,
) -> Result<(), ()> {
    if extent > MAX {
        return Err(());
    }
    if extent <= capacity {
        return Ok(());
    }
    // Never ask the heap for more than the file limit. A large positional
    // write may already exceed the geometric target and needs just one try.
    let doubled = (2 * capacity).max(8);
    if extent < doubled && doubled <= MAX && attempt(doubled) {
        return Ok(());
    }
    // Preserve some space for subsequent writes if the heap cannot fit a
    // second full-sized buffer. Skip duplicate or larger fallback requests.
    let smaller = (capacity + EXTRA).min(MAX);
    if extent < smaller && smaller < doubled && attempt(smaller) {
        return Ok(());
    }
    attempt(extent).then_some(()).ok_or(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn a_failed_double_does_not_reject_the_current_write() {
        let capacity = (78 << 20) - 16384;
        let end = capacity + 8192;
        for allowed in [capacity + EXTRA, end, end - 1] {
            let mut attempts = Vec::new();
            let result = reserve_with(capacity, end, |n| {
                attempts.push(n);
                n <= allowed
            });
            let mut expected = vec![capacity * 2, capacity + EXTRA];
            if allowed < capacity + EXTRA {
                expected.push(end);
            }
            assert_eq!(attempts, expected);
            assert_eq!(result.is_ok(), allowed >= end);
        }
    }

    #[test]
    fn no_duplicate_retry_or_reservation_beyond_the_file_limit() {
        for (capacity, extent, expected) in [
            (0, 65536, vec![65536]),
            (4096, 4100, vec![8192, 4100]),
            (1 << 20, 5 << 20, vec![5 << 20]),
            (4 << 20, 4 << 20, vec![]),
            (MAX - 1024, MAX - 1, vec![MAX, MAX - 1]),
            (MAX - 1024, MAX, vec![MAX]),
            (MAX, MAX + 1, vec![]),
        ] {
            let mut attempts = Vec::new();
            let result = reserve_with(capacity, extent, |n| {
                attempts.push(n);
                false
            });
            assert_eq!(attempts, expected);
            assert_eq!(result.is_ok(), extent <= capacity);
        }
    }

    #[test]
    fn reservation_alone_never_extends_or_changes_a_file() {
        let mut bytes = b"original".to_vec();
        reserve(&mut bytes, 12000).unwrap();
        assert!(bytes.capacity() >= 12000);
        assert_eq!(bytes, b"original");
        let size = bytes.capacity();
        assert_eq!(reserve(&mut bytes, usize::MAX), Err(()));
        assert_eq!(bytes.capacity(), size);
        assert_eq!(bytes, b"original");
    }
}
