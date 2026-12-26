//! Tiny standalone Win32/Win64 GUI program. The dialog result is used only for
//! local arithmetic output. The program imports KERNEL32 and USER32.
#![no_std]

unsafe extern "system" {
    fn MessageBoxW(owner: usize, body: *const u16, title: *const u16, flags: u32) -> i32;
    fn GetStdHandle(which: u32) -> usize;
    fn WriteFile(
        handle: usize,
        data: *const u8,
        bytes: u32,
        written: &mut u32,
        extra: usize,
    ) -> i32;
    fn ExitProcess(status: u32) -> !;
}

const TITLE: &[u16] = &[
    'О' as u16,
    'р' as u16,
    'б' as u16,
    'и' as u16,
    'т' as u16,
    'а' as u16,
    ' ' as u16,
    '·' as u16,
    ' ' as u16,
    'М' as u16,
    'а' as u16,
    'т' as u16,
    'е' as u16,
    'м' as u16,
    'а' as u16,
    'т' as u16,
    'и' as u16,
    'к' as u16,
    'а' as u16,
    0,
];
const BODY: &[u16] = &[
    'П' as u16,
    'о' as u16,
    'к' as u16,
    'а' as u16,
    'з' as u16,
    'а' as u16,
    'т' as u16,
    'ь' as u16,
    ' ' as u16,
    'р' as u16,
    'е' as u16,
    'з' as u16,
    'у' as u16,
    'л' as u16,
    'ь' as u16,
    'т' as u16,
    'а' as u16,
    'т' as u16,
    ' ' as u16,
    '6' as u16,
    ' ' as u16,
    '×' as u16,
    ' ' as u16,
    '7' as u16,
    '?' as u16,
    0,
];

#[unsafe(no_mangle)]
pub extern "system" fn WinMainCRTStartup() -> ! {
    // SAFETY: both UTF-16 constants are terminated. The output buffer is
    // static and the count remains writable during the synchronous write.
    unsafe {
        let answer = MessageBoxW(0, BODY.as_ptr(), TITLE.as_ptr(), 1);
        let (message, status): (&[u8], u32) = match answer {
            1 => (b"6 x 7 = 42\r\n", 0),
            2 => (b"Cancelled\r\n", 2),
            _ => (b"No answer\r\n", 3),
        };
        let mut written = 0;
        let ok = WriteFile(
            GetStdHandle(-11_i32 as u32),
            message.as_ptr(),
            message.len() as u32,
            &mut written,
            0,
        );
        ExitProcess(if ok != 0 && written == message.len() as u32 {
            status
        } else {
            4
        });
    }
}
