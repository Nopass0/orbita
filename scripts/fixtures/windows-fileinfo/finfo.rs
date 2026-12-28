//! Freestanding PE console program for Orbita's selected source.txt.
#![no_std]
use core::mem::MaybeUninit;

unsafe extern "system" {
    fn GetStdHandle(which: i32) -> usize;
    fn WriteFile(h: usize, buf: *const u8, size: u32, done: &mut u32, overlap: usize) -> i32;
    fn ReadFile(h: usize, buf: *mut u8, size: u32, done: &mut u32, overlap: usize) -> i32;
    fn GetLastError() -> u32;
    fn CloseHandle(h: usize) -> i32;
    fn ExitProcess(code: u32) -> !;
    fn CreateFileA(
        name: *const u8,
        access: u32,
        share: u32,
        sa: usize,
        mode: u32,
        flags: u32,
        template: usize,
    ) -> usize;
    fn GetFileAttributesA(name: *const u8) -> u32;
    fn GetFileAttributesExA(name: *const u8, level: u32, result: *mut [u32; 9]) -> i32;
    fn GetFileInformationByHandle(h: usize, result: *mut [u32; 13]) -> i32;
    fn GetFinalPathNameByHandleA(h: usize, out: *mut u8, size: u32, flags: u32) -> u32;
    fn GetFinalPathNameByHandleW(h: usize, out: *mut u16, size: u32, flags: u32) -> u32;
}

fn output(line: &[u8], code: u32) -> ! {
    let mut used = 0;
    // SAFETY: this write is synchronous. The static line fits in a DWORD.
    unsafe {
        if WriteFile(
            GetStdHandle(-11),
            line.as_ptr(),
            line.len() as u32,
            &mut used,
            0,
        ) == 0
            || used != line.len() as u32
        {
            ExitProcess(99);
        }
        ExitProcess(code);
    }
}

fn fail(stage: u32) -> ! {
    output(b"FILEINFO_FAILED\n", stage);
}

#[unsafe(no_mangle)]
pub extern "system" fn mainCRTStartup() -> ! {
    let name = b"C:\\source.txt\0".as_ptr();
    let other = b"hidden.txt\0".as_ptr();
    let mut attrs = MaybeUninit::<[u32; 9]>::uninit();
    let mut info = MaybeUninit::<[u32; 13]>::uninit();
    let mut path = [0xa5u8; 18];
    let mut wide = [0u16; 12];
    let mut byte = 0;
    let mut count = 0;
    // SAFETY: all names terminate in NUL. Copies target local buffers sized
    // for the Windows ABI. Inspect the structures only after success.
    unsafe {
        let h = CreateFileA(name, 0x8000_0000, 1, 0, 3, 0, 0);
        if h == usize::MAX {
            if GetLastError() == 5
                && GetFileAttributesA(name) == u32::MAX
                && GetLastError() == 5
                && GetFileAttributesExA(name, 0, attrs.as_mut_ptr()) == 0
                && GetLastError() == 5
            {
                output(b"FILEINFO_DENIED\n", 5);
            }
            fail(10);
        }
        if GetFileAttributesA(name) != 1
            || GetFileAttributesExA(name, 0, attrs.as_mut_ptr()) == 0
            || attrs.assume_init_ref()[0] != 1
            || attrs.assume_init_ref()[7] != 0
            || attrs.assume_init_ref()[8] != 7
        {
            fail(11);
        }
        if ReadFile(h, &mut byte, 1, &mut count, 0) == 0 || count != 1 || byte != b'O' {
            fail(12);
        }
        if GetFileInformationByHandle(h, info.as_mut_ptr()) == 0 {
            fail(13);
        }
        let data = info.assume_init_ref();
        if data[0] != 1 || data[8] != 0 || data[9] != 7 || data[10] != 1 {
            fail(14);
        }
        if GetFinalPathNameByHandleA(h, core::ptr::null_mut(), 0, 0) != 18
            || GetFinalPathNameByHandleA(h, path.as_mut_ptr(), 17, 0) != 18
            || path[0] != 0xa5
            || GetFinalPathNameByHandleA(h, path.as_mut_ptr(), 18, 0) != 17
            || GetFinalPathNameByHandleW(h, wide.as_mut_ptr(), 12, 12) != 11
        {
            fail(15);
        }
        for i in 0..18 {
            if path[i] != b"\\\\?\\C:\\source.txt\0"[i] {
                fail(16);
            }
        }
        for i in 0..12 {
            if wide[i] != b"\\source.txt\0"[i] as u16 {
                fail(17);
            }
        }
        if GetFileAttributesA(other) != u32::MAX
            || GetLastError() != 2
            || CreateFileA(other, 0x8000_0000, 1, 0, 3, 0, 0) != usize::MAX
            || GetLastError() != 2
        {
            fail(18);
        }
        if ReadFile(h, &mut byte, 1, &mut count, 0) == 0 || count != 1 || byte != b'r' {
            fail(19);
        }
        if CloseHandle(h) == 0
            || GetFileInformationByHandle(h, info.as_mut_ptr()) != 0
            || GetLastError() != 6
            || GetFinalPathNameByHandleW(h, wide.as_mut_ptr(), 12, 4) != 0
            || GetLastError() != 6
        {
            fail(20);
        }
        output(b"FILEINFO_OK\n", 0);
    }
}
