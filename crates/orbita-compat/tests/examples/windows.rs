//! Plain Win32/Win64 console program without a CRT. Only standard output and a
//! process exit code are used. No Orbita-specific imports are present.
#![no_std]

unsafe extern "system" {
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
    let message = b"Hello from Windows\r\n";
    let mut count = 0;
    // SAFETY: the constant buffer and the output count are valid throughout
    // the synchronous write. ExitProcess never returns to the entry point.
    unsafe {
        let handle = GetStdHandle(-11_i32 as u32);
        let ok = WriteFile(
            handle,
            message.as_ptr(),
            message.len() as u32,
            &mut count,
            0,
        );
        ExitProcess(if ok != 0 && count == message.len() as u32 {
            27
        } else {
            1
        });
    }
}
