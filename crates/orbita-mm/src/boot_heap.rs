use crate::PAGE_SIZE;

const MIB: usize = 1024 * 1024;
const PREFERRED_PAGES: usize = 256 * MIB / PAGE_SIZE;
const FALLBACK_PAGES: usize = 128 * MIB / PAGE_SIZE;

/// Резервирует непрерывную загрузочную кучу 256 МиБ или пробует 128 МиБ.
///
/// Прошивка может разделить карту памяти резервами, поэтому объём свободной
/// памяти сам по себе не гарантирует наличие непрерывного блока.
/// `allocate: impl FnMut(usize) -> Option<T>` принимает число страниц,
/// а не байт, и возвращает дескриптор `T` при успехе. Вызовы выполняются
/// по убыванию размера; после первого успеха резерв больше не запрашивается.
///
/// Возвращает `Option<(T, usize)>`: дескриптор и фактическое число страниц
/// или `None`, если оба запроса отклонены. Инициализируя аллокатор, умножайте
/// **фактическое** число страниц на `PAGE_SIZE`.
///
/// # Пример
///
/// ```
/// use orbita_mm::{PAGE_SIZE, try_boot_heap};
/// let fallback = 128 * 1024 * 1024 / PAGE_SIZE;
/// let heap = try_boot_heap(|pages| (pages == fallback).then_some("region"));
/// assert_eq!(heap, Some(("region", fallback)));
/// ```
pub fn try_boot_heap<T>(mut allocate: impl FnMut(usize) -> Option<T>) -> Option<(T, usize)> {
    [PREFERRED_PAGES, FALLBACK_PAGES]
        .into_iter()
        .find_map(|pages| allocate(pages).map(|allocation| (allocation, pages)))
}

/// Try a larger region for a desktop with an optional, large read-only
/// application volume. Leave 2 GiB for page tables and demand-paged apps.
/// Callers still use their usual fallback policy on fragmented machines.
pub fn try_bundle_boot_heap<T>(
    available_pages: u64,
    mut allocate: impl FnMut(usize) -> Option<T>,
) -> Option<(T, usize)> {
    const PER_MIB: usize = MIB / PAGE_SIZE;
    for size in [768, 640] {
        let pages = size * PER_MIB;
        if available_pages >= (pages + 2048 * PER_MIB) as u64
            && let Some(allocation) = allocate(pages)
        {
            return Some((allocation, pages));
        }
    }
    None
}

/// Leave at least two GiB of reported RAM for desktop applications before
/// trying a larger contiguous heap for files, the compositor and drivers.
/// Low-memory or fragmented machines retain the original boot fallback.
pub fn try_desktop_boot_heap<T>(
    available_pages: u64,
    mut allocate: impl FnMut(usize) -> Option<T>,
) -> Option<(T, usize)> {
    const PER_MIB: usize = MIB / PAGE_SIZE;
    for size in [512, 448] {
        let pages = size * PER_MIB;
        if available_pages >= (pages + 2048 * PER_MIB) as u64
            && let Some(allocation) = allocate(pages)
        {
            return Some((allocation, pages));
        }
    }
    try_boot_heap(allocate)
}

/// Prefer a larger heap for Live profiles only when UEFI reports enough
/// available pages. Keep spare frames for ring-3 programs and page tables.
/// Fragmented memory still uses the normal 256 MiB / 128 MiB fallback.
pub fn try_live_boot_heap<T>(
    available_pages: u64,
    mut allocate: impl FnMut(usize) -> Option<T>,
) -> Option<(T, usize)> {
    const PER_MIB: usize = MIB / PAGE_SIZE;
    for (size, spare) in [(512, 1024), (384, 300), (320, 300)] {
        let pages = size * PER_MIB;
        if available_pages >= (pages + spare * PER_MIB) as u64
            && let Some(allocation) = allocate(pages)
        {
            return Some((allocation, pages));
        }
    }
    try_boot_heap(allocate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_bundle_keeps_process_frames_and_can_fall_back_to_normal_live() {
        let pages = MIB / PAGE_SIZE;
        for (free, expected) in [
            (0, None),
            (2687, None),
            (2688, Some(640)),
            (2815, Some(640)),
            (2816, Some(768)),
        ] {
            let allocation = try_bundle_boot_heap((free * pages) as u64, Some);
            assert_eq!(allocation, expected.map(|n| (n * pages, n * pages)));
        }
        let mut attempts = [0; 3];
        let mut cursor = 0;
        let mut allocate = |n| {
            attempts[cursor] = n / pages;
            cursor += 1;
            (n == 512 * pages).then_some(true)
        };
        let result = try_bundle_boot_heap(u64::MAX, &mut allocate)
            .or_else(|| try_live_boot_heap(u64::MAX, &mut allocate));
        assert_eq!(result, Some((true, 512 * pages)));
        assert_eq!(attempts, [768, 640, 512]);
    }

    #[test]
    fn desktop_only_uses_larger_regions_with_a_two_gib_reserve() {
        let pages = MIB / PAGE_SIZE;
        for (free, expected) in [(0, 256), (2495, 256), (2496, 448), (2559, 448), (2560, 512)] {
            let allocation = try_desktop_boot_heap((free * pages) as u64, Some);
            assert_eq!(allocation, Some((expected * pages, expected * pages)));
        }
        let mut attempts = [0; 4];
        let mut cursor = 0;
        let fallback = try_desktop_boot_heap(u64::MAX, |n| {
            attempts[cursor] = n / pages;
            cursor += 1;
            (n == FALLBACK_PAGES).then_some(true)
        });
        assert_eq!(fallback, Some((true, FALLBACK_PAGES)));
        assert_eq!(attempts, [512, 448, 256, 128]);
        assert!(try_desktop_boot_heap(u64::MAX, |_| None::<()>).is_none());
    }

    #[test]
    fn live_reserves_process_frames_and_accepts_fragmented_low_memory() {
        let pages = MIB / PAGE_SIZE;
        for (free, expected) in [
            (0, 256),
            (619, 256),
            (620, 320),
            (683, 320),
            (684, 384),
            (1535, 384),
            (1536, 512),
        ] {
            assert_eq!(
                try_live_boot_heap((free * pages) as u64, Some),
                Some((expected * pages, expected * pages))
            );
        }
        let mut calls = 0;
        let r = try_live_boot_heap(u64::MAX, |n| {
            calls += 1;
            (n == FALLBACK_PAGES).then_some(1)
        });
        assert_eq!(r, Some((1, FALLBACK_PAGES)));
        assert_eq!(calls, 5);
    }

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
