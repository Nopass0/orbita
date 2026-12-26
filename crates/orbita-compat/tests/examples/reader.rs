//! Read the explicitly supplied note.txt through documented Windows file APIs.
#![no_std]

unsafe extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: usize,
        mode: u32,
        flags: u32,
        template: usize,
    ) -> usize;
    fn ReadFile(file: usize, bytes: *mut u8, count: u32, read: &mut u32, overlapped: usize) -> i32;
    fn CloseHandle(file: usize) -> i32;
    fn GetStdHandle(which: u32) -> usize;
    fn WriteFile(
        handle: usize,
        bytes: *const u8,
        count: u32,
        written: &mut u32,
        overlapped: usize,
    ) -> i32;
    fn ExitProcess(code: u32) -> !;
}

#[unsafe(no_mangle)]
pub extern "system" fn mainCRTStartup() -> ! {
    static NAME: [u16; 9] = [110, 111, 116, 101, 46, 116, 120, 116, 0];
    let mut buf = [0u8; 32];
    let mut count = 0;
    let mut written = 0;
    // SAFETY: the name is NUL terminated. Both calls transfer at most buf.len()
    // bytes and finish synchronously before the buffer is reused.
    unsafe {
        let f = CreateFileW(NAME.as_ptr(), 0x8000_0000, 1, 0, 3, 0x80, 0);
        if f == usize::MAX {
            ExitProcess(2);
        }
        let output = GetStdHandle(-11_i32 as u32);
        loop {
            if ReadFile(f, buf.as_mut_ptr(), buf.len() as u32, &mut count, 0) == 0 {
                ExitProcess(3);
            }
            if count == 0 {
                break;
            }
            if count > buf.len() as u32
                || WriteFile(output, buf.as_ptr(), count, &mut written, 0) == 0
                || count != written
            {
                ExitProcess(4);
            }
        }
        ExitProcess(if CloseHandle(f) != 0 { 0 } else { 5 });
    }
}
