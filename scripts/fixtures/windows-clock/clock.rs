//! One freestanding Windows console program for the x86 and x64 ABIs.
#![no_std]

unsafe extern "system" {
    fn QueryPerformanceCounter(out: &mut i64) -> i32;
    fn QueryPerformanceFrequency(out: &mut i64) -> i32;
    fn GetTickCount() -> u32;
    fn GetTickCount64() -> u64;
    fn GetSystemTimeAsFileTime(out: &mut [u32; 2]);
    fn SetLastError(error: u32);
    fn GetLastError() -> u32;
    fn GetStdHandle(which: i32) -> usize;
    fn WriteFile(h: usize, data: *const u8, n: u32, count: &mut u32, overlapped: usize) -> i32;
    fn ExitProcess(code: u32) -> !;
}

fn filetime() -> u64 {
    let mut pair = [0; 2];
    // SAFETY: FILETIME is two writable DWORDs in low, high order.
    unsafe { GetSystemTimeAsFileTime(&mut pair) };
    ((pair[1] as u64) << 32) | pair[0] as u64
}

fn check() -> u32 {
    let mut hz = 0;
    let mut start = 0;
    let mut end = 0;
    // SAFETY: all destinations are writable local variables of the declared width.
    unsafe {
        SetLastError(0x531);
        if QueryPerformanceFrequency(&mut hz) == 0 || hz != 10_000_000 {
            return 1;
        }
        if QueryPerformanceCounter(&mut start) == 0 || start < 0 {
            return 2;
        }
        let before = GetTickCount64();
        let low = GetTickCount();
        let wall = filetime();
        let after = GetTickCount64();
        if QueryPerformanceCounter(&mut end) == 0 || end <= start {
            return 3;
        }
        // Widen before subtracting so a single DWORD rollover is valid.
        let delta = (low as u64 + (1 << 32) - (before & 0xffff_ffff)) as u32;
        if after < before || delta as u64 > after - before {
            return 4;
        }
        // Orbita uses one monotonic origin. Compare intervals without
        // requiring a 64-bit division routine on the 32-bit target.
        if after > (u64::MAX - 9_999) / 10_000
            || before * 10_000 + 9_999 < start as u64
            || after * 10_000 > end as u64
        {
            return 5;
        }
        if wall < 116_444_736_000_000_000 || filetime() < wall {
            return 6;
        }
        if GetLastError() != 0x531 {
            return 7;
        }
    }
    0
}

fn message<const N: usize>(line: &'static [u8; N]) -> (*const u8, u32) {
    (line as *const [u8; N] as *const u8, N as u32)
}

#[unsafe(no_mangle)]
pub extern "system" fn mainCRTStartup() -> ! {
    let code = check();
    let (line, size) = if code == 0 {
        message(b"CLOCK_OK\n")
    } else {
        message(b"CLOCK_FAILED\n")
    };
    let mut count = 0;
    // SAFETY: the fixed line and output count cover this synchronous write.
    unsafe {
        if WriteFile(GetStdHandle(-11), line, size, &mut count, 0) == 0 || count != size {
            ExitProcess(99);
        }
        ExitProcess(code);
    }
}
