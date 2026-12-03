use crate::PAGE_SIZE;

const MIB: usize = 1024 * 1024;
const PREFERRED_PAGES: usize = 256 * MIB / PAGE_SIZE;
const FALLBACK_PAGES: usize = 128 * MIB / PAGE_SIZE;

/// Try a contiguous 256 MiB boot heap, falling back to 128 MiB.
///
/// Firmware reservations may split the memory map even when total free memory
/// exceeds 256 MiB. Returns the allocation and its actual page count; the
/// allocator must not treat a fallback allocation as the preferred size.
pub fn try_boot_heap<T>(mut allocate: impl FnMut(usize) -> Option<T>) -> Option<(T, usize)> {
    [PREFERRED_PAGES, FALLBACK_PAGES]
        .into_iter()
        .find_map(|pages| allocate(pages).map(|allocation| (allocation, pages)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_preferred_size_when_available() {
        let result = try_boot_heap(|pages| {
            assert_eq!(pages, PREFERRED_PAGES);
            Some(17)
        });
        assert_eq!(result, Some((17, PREFERRED_PAGES)));
    }

    #[test]
    fn retries_after_contiguous_allocation_failure() {
        let mut calls = [0; 2];
        let mut next = 0;
        let result = try_boot_heap(|pages| {
            calls[next] = pages;
            next += 1;
            (pages == FALLBACK_PAGES).then_some(29)
        });
        assert_eq!(calls, [PREFERRED_PAGES, FALLBACK_PAGES]);
        assert_eq!(result, Some((29, FALLBACK_PAGES)));
    }

    #[test]
    fn reports_failure_when_both_sizes_are_unavailable() {
        let mut attempts = 0;
        let result: Option<((), usize)> = try_boot_heap(|_| {
            attempts += 1;
            None
        });
        assert_eq!(result, None);
        assert_eq!(attempts, 2);
    }
}
