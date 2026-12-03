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
